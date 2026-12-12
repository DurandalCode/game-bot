//! The turn transition. One `World` holds every team; the shadow builds a
//! World from one team's observation, the local arena from a generated map.
//! Phase order follows the rules:
//! 1 active traps under mice, 2 spawn-delay damage, 3 turns and heals,
//! 4 dashes (+ traps on their way), 5 simultaneous hits, 6 recall,
//! 7 moves (+ traps on the way, then balls), 8 pickup, exit, penalties,
//! respawn, timers, regrowth.
use crate::api::{Command, MouseCmd, MoveResult, PublicError, TrapEventDto};
use crate::map::Grid;
use crate::model::*;
use crate::params::Params;
use crate::vision::Vision;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub score: i64,
    pub kills: u32,
    pub lost: u32,
    pub distance: u64,
    pub expedition: u32,
    /// dead + recalled in the current expedition (L in the penalty formula)
    pub exp_lost: u32,
    pub respawn_at: Option<u32>,
    pub joined: bool,
    pub evacuated: u32,
    pub coins_delivered: u32,
    pub penalties: i64,
    pub ring_best: u64,
    pub ball_deaths: u32,
    /// Counters for the optimizer interface (local engine data, not wire).
    /// Static traps (hatch, teleport) and balls that fired on own mice.
    pub trap_hits: u32,
    /// balls that hit own mice
    pub ball_hits: u32,
    /// dashes at an enemy that the engine executed (valid orders)
    pub attacks: u32,
    /// hits that reached a target (in front of the dash end, target alive,
    /// not immune); a hit absorbed by armor counts, with 0 damage
    pub hits: u32,
    /// hp taken from enemy mice by own hits
    pub damage_dealt: i64,
    /// hp own mice lost to enemy hits
    pub damage_received: i64,
    /// hp own mice lost to traps, balls and the spawn delay
    pub damage_other: i64,
    /// own mice recalled (also counted in `lost`)
    pub recalled: u32,
    pub last_moves: Vec<MoveResult>,
    pub last_trap_events: Vec<TrapEventDto>,
    /// own mice that left the map on the last turn and why (local engine
    /// data; the live moves[] has no such field, see README)
    pub last_outcomes: Vec<MouseOutcome>,
    pub logs: Vec<(u32, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct TeamCmd {
    pub recall: bool,
    pub mice: Vec<MouseCmd>,
}

#[derive(Clone, Debug)]
struct Regrow {
    at: u32,
    pos: Pos,
    cheese: bool,
    amount: u32,
}

/// Arbiter-only event (not visible to players).
#[derive(Clone, Debug, serde::Serialize)]
pub struct Event {
    pub turn: u32,
    pub kind: &'static str,
    pub team: usize,
    pub mouse: String,
    pub pos: Pos,
    pub value: i64,
}

#[derive(Clone, Debug)]
pub struct World {
    pub p: Params,
    pub grid: Grid,
    pub rng: Rng,
    pub round_id: String,
    pub turn: u32,
    pub mice: Vec<Mouse>,
    pub teams: Vec<Team>,
    pub coins: HashMap<Pos, u32>,
    pub cheese: HashMap<Pos, u32>,
    pub items: HashMap<Pos, [u32; 4]>,
    pub bags: HashMap<Pos, Bag>,
    pub traps: Vec<StaticTrap>,
    pub balls: Vec<Ball>,
    regrow: Vec<Regrow>,
    /// start-of-turn vision per mouse index (empty if not on map)
    pub vis: Vec<Vec<Pos>>,
    pub events: Vec<Event>,
    /// spawn zone each team's current expedition started in
    pub team_zone: Vec<Option<usize>>,
    /// when false (shadow), respawns and regrowth are not simulated
    pub full: bool,
    /// shadow: bags whose contents are unknown; picking them up is not simulated
    pub opaque_bags: std::collections::HashSet<Pos>,
    /// why mice left the map, by mouse id (absent = still on the map)
    pub fates: HashMap<String, Fate>,
    /// cells each mouse walked on the last turn (start cell first, last 4),
    /// by mouse index; only mice that moved or dashed. The wire field `walked`
    /// of a visible enemy.
    pub last_walked: HashMap<usize, Vec<Pos>>,
    /// mouse id -> first index in `mice`, extended lazily (mice are only ever
    /// appended, also by the shadow and tests that push them directly)
    id_index: std::cell::RefCell<(usize, HashMap<String, usize>)>,
    /// static traps by cell (indices into `traps`, in order), rebuilt at the
    /// start of every `step`; trap cells never move
    trap_at: HashMap<Pos, Vec<usize>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Wait,
    Turn(Dir),
    Heal(u32),
    Move,
    Dash,
    Invalid,
}

struct Plan {
    m: usize,
    act: Act,
    path: Vec<Pos>,
    requested: u32,
    target: Option<usize>,
    boost: bool,
    equip: Vec<Item>,
    reason: &'static str,
    // filled during resolution
    done: Vec<Pos>,
    interrupted: bool,
    /// a static trap fired under the mouse in phase 1 (interrupts move and dash)
    trapped: Option<TrapKind>,
}

fn trap_reason(kind: TrapKind) -> &'static str {
    match kind {
        TrapKind::Hatch => "trap",
        TrapKind::Teleport => "teleport",
    }
}

/// ceil(score * rate * lost), exact; no penalty on a non-positive score.
pub fn penalty(score: i64, rate: crate::params::Rate, lost: u32) -> i64 {
    rate.ceil_mul(score, lost)
}

impl World {
    pub fn new(p: Params, grid: Grid, seed: u64, round_id: String) -> World {
        World {
            p,
            grid,
            rng: Rng::new(seed),
            round_id,
            turn: 0,
            mice: Vec::new(),
            teams: Vec::new(),
            coins: HashMap::new(),
            cheese: HashMap::new(),
            items: HashMap::new(),
            bags: HashMap::new(),
            traps: Vec::new(),
            balls: Vec::new(),
            regrow: Vec::new(),
            vis: Vec::new(),
            events: Vec::new(),
            team_zone: Vec::new(),
            full: true,
            opaque_bags: Default::default(),
            fates: HashMap::new(),
            last_walked: HashMap::new(),
            id_index: Default::default(),
            trap_at: HashMap::new(),
        }
    }

    pub fn add_team(&mut self, id: &str, name: &str) -> usize {
        self.teams.push(Team { id: id.into(), name: name.into(), ..Default::default() });
        self.team_zone.push(None);
        self.teams.len() - 1
    }

    pub fn on_map(&self, t: usize) -> impl Iterator<Item = usize> + '_ {
        self.mice.iter().enumerate().filter(move |(_, m)| m.alive && m.team == t).map(|(i, _)| i)
    }

    pub fn speed(&self, m: &Mouse) -> usize {
        self.p.speed + if m.eq.boots { self.p.boots_bonus } else { 0 }
    }
    fn coin_cap(&self, m: &Mouse) -> u32 {
        self.p.carry_coins + if m.eq.belt { self.p.belt_bonus } else { 0 }
    }
    fn cheese_cap(&self, m: &Mouse) -> u32 {
        self.p.carry_cheese + if m.eq.belt { self.p.belt_bonus } else { 0 }
    }

    fn log(&mut self, t: usize, msg: String) {
        let turn = self.turn;
        self.teams[t].logs.push((turn, msg));
    }

    fn new_id(&mut self) -> String {
        let a = self.rng.next_u64();
        let b = self.rng.next_u64();
        format!(
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xffff,
            b >> 48,
            b & 0xffff_ffff_ffff
        )
    }

    // ---------------------------------------------------------------- spawn

    /// Spawn the squad of team `t` in a random free zone. Returns false if none is free.
    pub fn spawn(&mut self, t: usize) -> bool {
        let standing: std::collections::HashSet<Pos> = self.mice.iter().filter(|m| m.alive).map(|m| m.pos).collect();
        let occupied: Vec<bool> = self.grid.spawns.iter().map(|z| z.iter().any(|q| standing.contains(q))).collect();
        let free: Vec<usize> = (0..self.grid.spawns.len()).filter(|&z| !occupied[z]).collect();
        if free.is_empty() {
            return false;
        }
        let z = free[self.rng.below(free.len())];
        let mut cells = self.grid.spawns[z].clone();
        if self.p.spawn_rooms {
            // CONFIRMED: fresh squads stand on scattered cells of the room
            self.rng.shuffle(&mut cells);
        }
        for i in 0..self.p.squad_size {
            let id = self.new_id();
            let pos = cells[i % cells.len()];
            self.mice.push(Mouse {
                id,
                team: t,
                pos,
                facing: Dir::Up,
                hp: self.p.max_hp,
                coins: 0,
                cheese: 0,
                eq: Equipment::default(),
                dash_ready_at: 0,
                immunity: 0,
                left_spawn: false,
                spawned_at: self.turn,
                alive: true,
                    trail: vec![pos],
                distance: 0,
                ring_run: 0,
            });
            self.vis.push(Vec::new());
        }
        let team = &mut self.teams[t];
        team.joined = true;
        team.expedition += 1;
        team.exp_lost = 0;
        team.respawn_at = None;
        self.team_zone[t] = Some(z);
        true
    }

    // --------------------------------------------------------------- vision

    pub fn occupancy(&self) -> Vec<u16> {
        let mut occ = vec![0u16; self.grid.tiles.len()];
        for m in self.mice.iter().filter(|m| m.alive) {
            if let Some(i) = self.grid.idx(m.pos) {
                occ[i] += 1;
            }
        }
        occ
    }

    pub fn refresh_vision(&mut self) {
        let occ = self.occupancy();
        let v = Vision { grid: &self.grid, mice: &occ };
        let mut vis = vec![Vec::new(); self.mice.len()];
        for (i, m) in self.mice.iter().enumerate() {
            if m.alive {
                let mut out = Vec::new();
                // a mouse does not occlude itself; others on its cell do not either
                if self.p.vision_centre_line {
                    v.visible_with(m.pos, m.facing, crate::vision::Rule::SERVER_V2, &mut out);
                } else {
                    v.visible(m.pos, m.facing, &mut out);
                }
                vis[i] = out;
            }
        }
        self.vis = vis;
    }

    pub fn sees(&self, viewer: usize, cell: Pos) -> bool {
        self.vis.get(viewer).is_some_and(|v| v.contains(&cell))
    }

    // ----------------------------------------------------------------- tick

    /// Record cells actually walked; keep the last four.
    fn walked(&mut self, m: usize, cells: &[Pos]) {
        let trail = &mut self.mice[m].trail;
        trail.extend_from_slice(cells);
        if trail.len() > 4 {
            let cut = trail.len() - 4;
            trail.drain(..cut);
        }
    }

    /// The wire `walked` of the last turn: start cell, then the cells walked,
    /// the last four. ASSUMPTION: a teleport destination is not listed.
    fn note_walked(&mut self, m: usize, start: Pos, done: &[Pos]) {
        let mut cells = vec![start];
        cells.extend_from_slice(done);
        if cells.len() > 4 {
            cells.drain(..cells.len() - 4);
        }
        self.last_walked.insert(m, cells);
    }

    /// Ball hits as the engine of the sol-selection-100 experiment resolved
    /// them (local-123): mice in index order, the event at the mouse's end
    /// cell, a disarmed ball keeps its own path.
    fn ball_hits_local_123(
        &mut self,
        bi: usize,
        turn: u32,
        cells: &[(Pos, Dir)],
        start_pos: &[Pos],
        traveled: &HashMap<usize, Vec<Pos>>,
    ) {
        let armed = self.balls[bi].active_from <= turn;
        for m in 0..self.mice.len() {
            if !self.mice[m].alive || !armed || (self.p.ball_single_hit && self.balls[bi].active_from > turn) {
                continue;
            }
            let mut path = vec![start_pos.get(m).copied().unwrap_or(self.mice[m].pos)];
            if let Some(tr) = traveled.get(&m) {
                path.extend(tr.iter().copied());
            }
            path.push(self.mice[m].pos);
            if path.iter().any(|q| cells.iter().any(|(c, _)| c == q)) {
                self.damage_from_trap(m, self.p.ball_pct);
                if self.p.ball_rearm > 0 {
                    self.balls[bi].active_from = turn + self.p.ball_rearm;
                }
                let t = self.mice[m].team;
                self.teams[t].trap_hits += 1;
                self.teams[t].ball_hits += 1;
                let id = self.mice[m].id.clone();
                let pos = self.mice[m].pos;
                self.teams[t].last_trap_events.push(TrapEventDto { mouse_id: id.clone(), position: [pos.0, pos.1], kind: "ball".into() });
                self.events.push(Event { turn, kind: "ball", team: t, mouse: id, pos, value: 0 });
                if self.p.ball_single_hit {
                    break;
                }
            }
        }
    }

    /// `POST /api/move` as the test server answers it: always HTTP 200 and
    /// `{"code": 0, "errors": [...]}`; a refusal is a non-empty `errors`.
    ///
    /// CONFIRMED texts (2026-12-11): an empty `mice` list, `heal` above the
    /// pocket, a `target` that is not an enemy this mouse sees, `boost`
    /// without a dash. Unknown fields are ignored. A path with a gap (or a
    /// diagonal, or too long) gets no error: the command is taken and the
    /// mouse does not move (`step` marks it invalid).
    /// ASSUMPTION: a refusal drops the whole body, and the texts carry no
    /// mouse id prefix (the server's exact framing was not recorded).
    pub fn validate_command(&self, t: usize, cmd: &Command) -> PublicError {
        let mut errors = Vec::new();
        if cmd.mice.is_empty() && !cmd.recall {
            errors.push("empty command: no mouse paths provided".to_string());
        }
        if cmd.recall && self.p.server_wire {
            // CONFIRMED (34 refusals, 2026-12-11/12): a recall with more than
            // `recall_threshold` mice on the map is refused with this text.
            let active = self.on_map(t).count();
            if active > self.p.recall_threshold {
                errors.push(format!(
                    "recall needs fewer than {} active mice, the squad has {active}",
                    self.p.recall_threshold + 1
                ));
            }
        }
        for c in &cmd.mice {
            let Some(m) = self.find_mouse(&c.id).filter(|&m| self.mice[m].team == t && self.mice[m].alive) else {
                // ASSUMPTION: an unknown id is ignored silently
                continue;
            };
            let mouse = &self.mice[m];
            if let Some(h) = c.heal {
                if h > mouse.cheese as i64 {
                    errors.push(format!("heal {h} exceeds {} cheese in the pocket", mouse.cheese));
                }
            }
            match &c.target {
                Some(tid) => {
                    let visible_enemy = self.find_mouse(tid).is_some_and(|ti| {
                        let e = &self.mice[ti];
                        e.alive && e.team != t && self.sees(m, e.pos)
                    });
                    if !visible_enemy {
                        errors.push("target is not an enemy visible to this mouse".to_string());
                    }
                }
                None if c.boost => errors.push("boost is only for a dash".to_string()),
                None => {}
            }
        }
        PublicError { code: 0, errors }
    }

    /// Validate like the server, then (if accepted) the command is the team's
    /// order for `step`. Returns the reply and the command to play.
    pub fn submit(&self, t: usize, cmd: &Command) -> (PublicError, Option<TeamCmd>) {
        let reply = self.validate_command(t, cmd);
        let order = reply.errors.is_empty().then(|| TeamCmd { recall: cmd.recall, mice: cmd.mice.clone() });
        (reply, order)
    }

    fn leave(&mut self, m: usize, fate: Fate) {
        self.mice[m].alive = false;
        let t = self.mice[m].team;
        let id = self.mice[m].id.clone();
        self.fates.insert(id.clone(), fate);
        self.teams[t].last_outcomes.push(MouseOutcome { mouse_id: id, fate });
    }

    /// Fate of mouse `m`: OnMap while it is on the map.
    pub fn fate(&self, m: usize) -> Fate {
        if self.mice[m].alive {
            Fate::OnMap
        } else {
            self.fates.get(&self.mice[m].id).copied().unwrap_or(Fate::Dead)
        }
    }

    fn find_mouse(&self, id: &str) -> Option<usize> {
        let mut cache = self.id_index.borrow_mut();
        let (seen, map) = &mut *cache;
        if *seen > self.mice.len() {
            // mice were removed (never done by the engine): rebuild
            *seen = 0;
            map.clear();
        }
        for i in *seen..self.mice.len() {
            map.entry(self.mice[i].id.clone()).or_insert(i);
        }
        *seen = self.mice.len();
        map.get(id).copied().filter(|&i| self.mice[i].id == id)
    }

    /// Mice on the map per team, in one pass.
    fn alive_per_team(&self) -> Vec<usize> {
        let mut n = vec![0; self.teams.len()];
        for m in self.mice.iter().filter(|m| m.alive) {
            if let Some(c) = n.get_mut(m.team) {
                *c += 1;
            }
        }
        n
    }

    fn damage_from_trap(&mut self, m: usize, pct: i32) -> i32 {
        let mouse = &mut self.mice[m];
        if mouse.eq.cap {
            mouse.eq.cap = false;
            return 0;
        }
        let d = (self.p.max_hp * pct + 99) / 100;
        mouse.hp -= d;
        let t = mouse.team;
        self.teams[t].damage_other += d as i64;
        d
    }

    fn teleport_cell(&mut self, from: Pos) -> Pos {
        let r = self.p.teleport_radius;
        let standing: std::collections::HashSet<Pos> = self.mice.iter().filter(|m| m.alive).map(|m| m.pos).collect();
        let mut opts = Vec::new();
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy > r * r {
                    continue;
                }
                let q = (from.0 + dx, from.1 + dy);
                let t = self.grid.tile(q);
                if t == Tile::Floor && !standing.contains(&q) && q != from && !self.trap_at.contains_key(&q) {
                    opts.push(q);
                }
            }
        }
        if opts.is_empty() {
            from
        } else {
            opts[self.rng.below(opts.len())]
        }
    }

    fn active_trap_at(&self, q: Pos) -> Option<usize> {
        let list = self.trap_at.get(&q)?;
        list.iter().copied().find(|&i| self.traps[i].active_from <= self.turn)
    }

    fn index_traps(&mut self) {
        self.trap_at.clear();
        for (i, t) in self.traps.iter().enumerate() {
            self.trap_at.entry(t.pos).or_default().push(i);
        }
    }

    /// Fire static trap `ti` on mouse `m`. Returns true if it interrupts.
    fn fire_trap(&mut self, ti: usize, m: usize) -> TrapKind {
        let turn = self.turn;
        let kind = self.traps[ti].kind;
        let pos = self.traps[ti].pos;
        self.traps[ti].active_from = turn + self.p.trap_rearm;
        let t = self.mice[m].team;
        self.teams[t].trap_hits += 1;
        let id = self.mice[m].id.clone();
        match kind {
            TrapKind::Hatch => {
                let d = self.damage_from_trap(m, self.p.hatch_pct);
                self.events.push(Event { turn, kind: "hatch", team: t, mouse: id.clone(), pos, value: d as i64 });
                self.teams[t].last_trap_events.push(TrapEventDto { mouse_id: id, position: [pos.0, pos.1], kind: "hatch".into() });
            }
            TrapKind::Teleport => {
                let to = self.teleport_cell(pos);
                self.mice[m].pos = to;
                self.walked(m, &[to]);
                // CONFIRMED on the test server (4 teleports, 2026-12-11): a
                // teleport leaves no trapEvent, only `reason "teleport"` in moves.
                self.events.push(Event { turn, kind: "teleport", team: t, mouse: id.clone(), pos: to, value: 0 });
                if !self.p.teleport_silent {
                    self.teams[t].last_trap_events.push(TrapEventDto { mouse_id: id, position: [pos.0, pos.1], kind: "teleport".into() });
                }
            }
        }
        kind
    }

    /// Kill mice with hp <= 0: drop a bag, count losses. `credit` maps mouse -> killer team.
    fn reap(&mut self, credit: &HashMap<usize, usize>, cause: &'static str, results: &mut HashMap<usize, MoveResult>) {
        for m in 0..self.mice.len() {
            if !self.mice[m].alive || self.mice[m].hp > 0 {
                continue;
            }
            let mouse = self.mice[m].clone();
            self.leave(m, Fate::Dead);
            let mut bag = self.bags.remove(&mouse.pos).unwrap_or_default();
            bag.coins += mouse.coins;
            bag.cheese += mouse.cheese;
            for it in Item::ALL {
                if mouse.eq.has(it) {
                    bag.items[it.idx()] += 1;
                }
            }
            if !bag.is_empty() {
                self.bags.insert(mouse.pos, bag);
            }
            let t = mouse.team;
            self.teams[t].lost += 1;
            self.teams[t].exp_lost += 1;
            if cause == "ball" {
                self.teams[t].ball_deaths += 1;
            }
            if let Some(&k) = credit.get(&m) {
                self.teams[k].kills += 1;
                self.teams[k].score += 1;
            }
            self.events.push(Event { turn: self.turn, kind: "death", team: t, mouse: mouse.id.clone(), pos: mouse.pos, value: credit.get(&m).map_or(-1, |&k| k as i64) });
            self.log(t, format!("mouse {} died at [{} {}]: {}", mouse.id, mouse.pos.0, mouse.pos.1, cause));
            if let Some(r) = results.get_mut(&m) {
                r.alive = false;
                r.completed = false;
                if r.reason.is_empty() {
                    // CONFIRMED on the test server: a mouse killed by a ball
                    // gets reason "trap" (steps keep the walked count).
                    // ASSUMPTION: "dead" for deaths from hits and spawn delay.
                    let trap = self.p.ball_server_resolution && matches!(cause, "ball" | "trap");
                    r.reason = if trap { "trap" } else { "dead" }.into();
                }
            }
        }
    }

    fn plan_for(&self, m: usize, c: &MouseCmd) -> Plan {
        let mouse = &self.mice[m];
        let mut pl = Plan {
            m,
            act: Act::Wait,
            path: Vec::new(),
            requested: 0,
            target: None,
            boost: c.boost,
            equip: Vec::new(),
            reason: "",
            done: Vec::new(),
            interrupted: false,
            trapped: None,
        };
        for e in &c.equip {
            match Item::parse(e) {
                Some(it) => pl.equip.push(it),
                None => {
                    pl.act = Act::Invalid;
                    pl.reason = "invalid";
                    return pl;
                }
            }
        }
        let path: Vec<Pos> = c.path.as_ref().map(|v| v.iter().map(|q| (q[0], q[1])).collect()).unwrap_or_default();
        pl.requested = path.len() as u32;
        let adjacent = |from: Pos, path: &[Pos]| {
            let mut prev = from;
            path.iter().all(|&q| {
                let ok = manhattan(prev, q) == 1;
                prev = q;
                ok
            })
        };
        let bad = |pl: &mut Plan| {
            pl.act = Act::Invalid;
            pl.reason = "invalid";
        };
        if let Some(tid) = &c.target {
            pl.act = Act::Dash;
            pl.path = path.clone();
            pl.requested = path.len().saturating_sub(1) as u32;
            let Some(ti) = self.find_mouse(tid) else {
                bad(&mut pl);
                return pl;
            };
            let target = &self.mice[ti];
            let range = if c.boost { self.p.dash_boosted_range } else { self.p.dash_range }
                + if mouse.eq.boots { self.p.boots_bonus } else { 0 };
            let last_dir_ok = match path.len() {
                0 => false,
                1 => Dir::from_step(mouse.pos, path[0]) == Some(mouse.facing),
                n => Dir::from_step(path[n - 2], path[n - 1]) == Some(mouse.facing),
            };
            if !target.alive
                || target.team == mouse.team
                || !self.sees(m, target.pos)
                || self.turn < mouse.dash_ready_at
                || path.is_empty()
                || *path.last().unwrap() != target.pos
                || path.len() - 1 > range
                || !adjacent(mouse.pos, &path)
                || !last_dir_ok
            {
                bad(&mut pl);
                return pl;
            }
            pl.target = Some(ti);
            return pl;
        }
        if !path.is_empty() {
            if path.len() > self.speed(mouse) || !adjacent(mouse.pos, &path) {
                bad(&mut pl);
                return pl;
            }
            pl.act = Act::Move;
            pl.path = path;
            return pl;
        }
        if let Some(h) = c.heal {
            if h < 1 || h as u32 > mouse.cheese || c.facing.is_some() {
                bad(&mut pl);
                return pl;
            }
            pl.act = Act::Heal(h as u32);
            return pl;
        }
        if let Some(f) = &c.facing {
            match Dir::parse(f) {
                Some(d) => pl.act = Act::Turn(d),
                None => bad(&mut pl),
            }
        }
        pl
    }

    /// Walk `path` from the mouse's cell: stop before wall/border/spawn entry,
    /// stop on an active static trap. Returns (cells done, stop reason, trap index).
    fn walk(&self, m: usize, path: &[Pos]) -> (Vec<Pos>, &'static str, Option<usize>) {
        let mut cur = self.mice[m].pos;
        let mut done = Vec::new();
        for &q in path {
            let t = self.grid.tile(q);
            if t == Tile::Outside {
                return (done, "border", None);
            }
            if !t.walkable() {
                return (done, "wall", None);
            }
            if t.is_spawn() && !self.grid.tile(cur).is_spawn() {
                return (done, "spawn", None);
            }
            done.push(q);
            cur = q;
            if let Some(ti) = self.active_trap_at(q) {
                return (done, "", Some(ti));
            }
        }
        (done, "", None)
    }

    /// Simultaneous end-cell contests: the shortest remaining path keeps the
    /// cell, the others step back by one; all tied claimants step back.
    fn resolve_contests(&self, movers: &mut [(usize, Vec<Pos>)], reasons: &mut HashMap<usize, &'static str>) {
        let moving: std::collections::HashSet<usize> = movers.iter().map(|(j, _)| *j).collect();
        let standing: Vec<(usize, Pos)> = self
            .mice
            .iter()
            .enumerate()
            .filter(|(i, m)| m.alive && !moving.contains(i))
            .map(|(i, m)| (i, m.pos))
            .collect();
        let mut total: usize = movers.iter().map(|(_, d)| d.len()).sum();
        loop {
            let mut claims: HashMap<Pos, Vec<(usize, usize)>> = HashMap::new(); // cell -> (mover slot or usize::MAX, len)
            for (k, (m, done)) in movers.iter().enumerate() {
                let end = done.last().copied().unwrap_or(self.mice[*m].pos);
                claims.entry(end).or_default().push((k, done.len()));
            }
            for (_, p) in &standing {
                if let Some(v) = claims.get_mut(p) {
                    v.push((usize::MAX, 0));
                }
            }
            let mut changed = false;
            for (_, v) in claims {
                if v.len() < 2 {
                    continue;
                }
                let min = v.iter().map(|x| x.1).min().unwrap();
                let n_min = v.iter().filter(|x| x.1 == min).count();
                for (k, len) in v {
                    if k == usize::MAX || len == 0 {
                        continue;
                    }
                    if len > min || n_min > 1 {
                        movers[k].1.pop();
                        reasons.insert(movers[k].0, "collision");
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
            let now: usize = movers.iter().map(|(_, d)| d.len()).sum();
            assert!(now < total, "contest resolution must shorten some path");
            total = now;
        }
    }

    /// Process one turn. `cmds[t]` is team t's command (None = all wait).
    pub fn step(&mut self, cmds: &[Option<TeamCmd>]) {
        let turn = self.turn;
        self.index_traps();
        for t in &mut self.teams {
            t.last_moves.clear();
            t.last_trap_events.clear();
            t.last_outcomes.clear();
        }
        self.last_walked.clear();
        let start_count: Vec<usize> = self.alive_per_team();
        let start_pos: Vec<Pos> = self.mice.iter().map(|m| m.pos).collect();

        // plans
        let mut plans: Vec<Plan> = Vec::new();
        let mut recall = vec![false; self.teams.len()];
        for (t, cmd) in cmds.iter().enumerate() {
            let Some(cmd) = cmd else { continue };
            // accepted only while at most recall_threshold mice are on the map at
            // the start of the turn; then the squad skips its own actions (others'
            // hits before phase 6 still land)
            recall[t] = cmd.recall && start_count[t] > 0 && start_count[t] <= self.p.recall_threshold;
            if cmd.recall && !recall[t] {
                self.log(t, format!("recall ignored: {} mice on the map", start_count[t]));
            }
            if recall[t] {
                continue;
            }
            for c in &cmd.mice {
                let Some(m) = self.find_mouse(&c.id) else { continue };
                if self.mice[m].team != t {
                    continue;
                }
                if !self.mice[m].alive {
                    continue;
                }
                let pl = self.plan_for(m, c);
                if pl.act == Act::Invalid {
                    let id = self.mice[m].id.clone();
                    self.log(t, format!("mouse {id} command invalid"));
                }
                plans.push(pl);
            }
        }
        // first plan of each mouse (a repeated id keeps its first order, as a
        // linear search did)
        let mut plan_of: HashMap<usize, usize> = HashMap::with_capacity(plans.len());
        for (k, pl) in plans.iter().enumerate() {
            plan_of.entry(pl.m).or_insert(k);
        }
        let mut results: HashMap<usize, MoveResult> = HashMap::new();
        for pl in &plans {
            let m = &self.mice[pl.m];
            let action = match pl.act {
                Act::Wait => "wait",
                Act::Turn(_) => "turn",
                Act::Heal(_) => "heal",
                Act::Move => "move",
                Act::Dash => "dash",
                Act::Invalid => {
                    if pl.target.is_some() || pl.requested > 0 && pl.path.is_empty() { "dash" } else { "move" }
                }
            };
            results.insert(pl.m, MoveResult {
                mouse_id: m.id.clone(),
                action: action.into(),
                alive: true,
                completed: pl.act != Act::Invalid,
                facing: m.facing.name().into(),
                position: [m.pos.0, m.pos.1],
                reason: pl.reason.into(),
                requested: pl.requested,
                steps: 0,
            });
        }
        let nocredit = HashMap::new();

        // 1. active traps under standing mice
        for m in 0..self.mice.len() {
            if !self.mice[m].alive {
                continue;
            }
            if let Some(ti) = self.active_trap_at(self.mice[m].pos) {
                let kind = self.fire_trap(ti, m);
                if let Some(pl) = plan_of.get(&m).map(|&k| &mut plans[k]) {
                    pl.trapped = Some(kind);
                }
            }
        }
        self.reap(&nocredit, "trap", &mut results);

        // 2. spawn delay damage
        for m in 0..self.mice.len() {
            let mouse = &self.mice[m];
            if mouse.alive && self.grid.tile(mouse.pos).is_spawn() && turn >= mouse.spawned_at + self.p.spawn_grace {
                let d = (self.p.max_hp * self.p.spawn_dmg_pct + 99) / 100;
                self.mice[m].hp -= d;
                let t = self.mice[m].team;
                self.teams[t].damage_other += d as i64;
            }
        }
        self.reap(&nocredit, "spawn", &mut results);

        // 3. turns and heals
        for pl in &plans {
            let m = pl.m;
            if !self.mice[m].alive {
                continue;
            }
            match pl.act {
                Act::Turn(d) => self.mice[m].facing = d,
                Act::Heal(n) => {
                    let max = self.p.max_hp;
                    let mouse = &mut self.mice[m];
                    if mouse.hp < max {
                        mouse.cheese -= n;
                        mouse.hp = (mouse.hp + self.p.heal_hp * n as i32).min(max);
                    }
                }
                _ => {}
            }
        }

        // 4. dashes
        let mut dash_reasons: HashMap<usize, &'static str> = HashMap::new();
        let mut dashers: Vec<(usize, Vec<Pos>)> = Vec::new();
        for pl in plans.iter_mut().filter(|p| p.act == Act::Dash) {
            let m = pl.m;
            if !self.mice[m].alive {
                pl.interrupted = true;
                continue;
            }
            if pl.boost {
                if self.mice[m].cheese < self.p.dash_boost_cost {
                    pl.interrupted = true;
                    dash_reasons.insert(m, "noCheese");
                    continue;
                }
                self.mice[m].cheese -= self.p.dash_boost_cost;
            }
            self.mice[m].dash_ready_at = turn + self.p.dash_cooldown;
            self.mice[m].immunity = 0;
            let t = self.mice[m].team;
            self.teams[t].attacks += 1;
            if let Some(kind) = pl.trapped {
                // interrupted before the first step: cheese and cooldown are not refunded
                pl.interrupted = true;
                dash_reasons.insert(m, trap_reason(kind));
                continue;
            }
            let steps = &pl.path[..pl.path.len() - 1];
            let (done, reason, _trap) = self.walk(m, steps);
            if !reason.is_empty() {
                dash_reasons.insert(m, reason);
            }
            dashers.push((m, done));
        }
        self.resolve_contests(&mut dashers, &mut dash_reasons);
        let mut traveled: HashMap<usize, Vec<Pos>> = HashMap::new();
        for (m, done) in &dashers {
            let m = *m;
            let facing = self.mice[m].facing;
            if let Some(&end) = done.last() {
                self.mice[m].distance += done.len() as u64;
                self.mice[m].pos = end;
            }
            self.mice[m].facing = facing; // head keeps its facing
            self.walked(m, done);
            self.note_walked(m, start_pos[m], done);
            traveled.insert(m, done.clone());
            if let Some(pl) = plan_of.get(&m).map(|&k| &mut plans[k]) {
                pl.done = done.clone();
            }
        }
        // A teleport must see every resolved dash endpoint as occupied.
        for &(m, ref done) in &dashers {
            if let Some(ti) = self.active_trap_at(self.mice[m].pos).filter(|_| !done.is_empty()) {
                self.fire_trap(ti, m);
                dash_reasons.insert(m, if self.traps[ti].kind == TrapKind::Hatch { "trap" } else { "teleport" });
                if let Some(pl) = plan_of.get(&m).map(|&k| &mut plans[k]) {
                    pl.interrupted = true;
                }
            }
        }
        self.reap(&nocredit, "trap", &mut results);

        // 5. simultaneous hits
        let mut hits: Vec<(usize, usize, i32)> = Vec::new(); // attacker, target, damage
        for pl in plans.iter().filter(|p| p.act == Act::Dash && !p.interrupted) {
            let a = pl.m;
            let Some(ti) = pl.target else { continue };
            if !self.mice[a].alive || !self.mice[ti].alive {
                continue;
            }
            let ahead = self.mice[a].facing.step(self.mice[a].pos);
            if self.mice[ti].pos != ahead {
                dash_reasons.entry(a).or_insert("collision");
                continue;
            }
            let af = self.mice[a].facing;
            let tf = self.mice[ti].facing;
            let dmg = if af == tf {
                self.p.dmg_back
            } else if af == tf.opposite() {
                self.p.dmg_front
            } else {
                self.p.dmg_side
            };
            hits.push((a, ti, dmg));
        }
        let mut dealt: HashMap<usize, HashMap<usize, i32>> = HashMap::new(); // target -> team -> dmg
        let mut new_hp: HashMap<usize, i32> = HashMap::new();
        for &(a, ti, dmg) in &hits {
            let target = &mut self.mice[ti];
            if target.immunity > 0 {
                continue;
            }
            let applied = if target.eq.armor {
                target.eq.armor = false;
                0
            } else {
                dmg
            };
            *new_hp.entry(ti).or_insert(target.hp) -= applied;
            let (at, tt) = (self.mice[a].team, self.mice[ti].team);
            self.teams[at].hits += 1;
            self.teams[at].damage_dealt += applied as i64;
            self.teams[tt].damage_received += applied as i64;
            *dealt.entry(ti).or_default().entry(self.mice[a].team).or_default() += applied;
            self.events.push(Event { turn, kind: "hit", team: self.mice[a].team, mouse: self.mice[a].id.clone(), pos: self.mice[ti].pos, value: applied as i64 });
        }
        for (ti, hp) in new_hp {
            self.mice[ti].hp = hp;
        }
        let mut credit = HashMap::new();
        for (ti, by_team) in &dealt {
            if self.mice[*ti].hp > 0 {
                continue;
            }
            let max = by_team.values().copied().max().unwrap_or(0);
            let leaders: Vec<usize> = by_team.iter().filter(|(_, &d)| d == max).map(|(&t, _)| t).collect();
            if max > 0 && leaders.len() == 1 {
                credit.insert(*ti, leaders[0]);
            }
        }
        self.reap(&credit, "hit", &mut results);

        // 6. recall
        for t in 0..self.teams.len() {
            if recall[t] {
                let ids: Vec<usize> = self.on_map(t).collect();
                for m in ids {
                    self.leave(m, Fate::Recalled);
                    self.teams[t].exp_lost += 1;
                    self.teams[t].lost += 1;
                    self.teams[t].recalled += 1;
                    let mouse = &self.mice[m];
                    let r = results.entry(m).or_insert_with(|| MoveResult {
                        mouse_id: mouse.id.clone(),
                        action: "recall".into(),
                        ..Default::default()
                    });
                    r.action = "recall".into();
                    r.reason = "recalled".into();
                    r.alive = false;
                    // CONFIRMED on the test server (237 of 237 recalled mice,
                    // 2026-12-11/12): completed false, requested 0, steps 0,
                    // position and facing where the mouse was recalled.
                    // local-123 keeps the sol-selection-100 engine's `true`.
                    r.completed = !self.p.server_wire;
                    r.requested = 0;
                    r.steps = 0;
                    r.position = [mouse.pos.0, mouse.pos.1];
                    r.facing = mouse.facing.name().into();
                }
            }
        }

        // 7. moves
        let mut move_reasons: HashMap<usize, &'static str> = HashMap::new();
        let mut movers: Vec<(usize, Vec<Pos>)> = Vec::new();
        for pl in plans.iter().filter(|p| p.act == Act::Move) {
            let m = pl.m;
            if !self.mice[m].alive {
                continue;
            }
            if let Some(kind) = pl.trapped {
                move_reasons.insert(m, trap_reason(kind));
                continue;
            }
            let (done, reason, _) = self.walk(m, &pl.path);
            if !reason.is_empty() {
                move_reasons.insert(m, reason);
            }
            movers.push((m, done));
        }
        self.resolve_contests(&mut movers, &mut move_reasons);
        for (m, done) in &movers {
            let m = *m;
            if let Some(&end) = done.last() {
                let prev = if done.len() >= 2 { done[done.len() - 2] } else { self.mice[m].pos };
                if let Some(d) = Dir::from_step(prev, end) {
                    self.mice[m].facing = d;
                }
                let ring = done.iter().filter(|&&q| self.grid.on_outer_ring(q)).count() as u64;
                let mouse = &mut self.mice[m];
                mouse.distance += done.len() as u64;
                mouse.pos = end;
                mouse.ring_run += ring;
            }
            self.walked(m, done);
            self.note_walked(m, start_pos[m], done);
            traveled.entry(m).or_default().extend(done.iter().copied());
        }
        // A teleport must see every resolved movement endpoint as occupied.
        for &(m, ref done) in &movers {
            if let Some(ti) = self.active_trap_at(self.mice[m].pos).filter(|_| !done.is_empty()) {
                let kind = self.fire_trap(ti, m);
                move_reasons.insert(m, if kind == TrapKind::Hatch { "trap" } else { "teleport" });
            }
        }
        self.reap(&nocredit, "trap", &mut results);
        // balls. CONFIRMED on the test server: a ball rolls `ball_speed` = 6
        // cells per turn (the rules say 4) and keeps rolling while disarmed.
        let mut ball_cells: Vec<Vec<(Pos, Dir)>> = Vec::new();
        for b in self.balls.iter_mut() {
            let mut cells = vec![(b.pos, b.dir)];
            for _ in 0..self.p.ball_speed {
                let mut n = b.dir.step(b.pos);
                let blocked = |q: Pos| !self.grid.tile(q).walkable() || self.grid.tile(q).is_spawn() || self.grid.tile(q) == Tile::Exit;
                if blocked(n) {
                    b.dir = b.dir.opposite();
                    n = b.dir.step(b.pos);
                    if blocked(n) {
                        break;
                    }
                }
                b.pos = n;
                cells.push((n, b.dir));
            }
            ball_cells.push(cells);
        }
        // cells each mouse occupied this turn (start, walked, end) -> mice, in
        // index order; the same sets the per-ball scan below used to rebuild
        let mut on_path: HashMap<Pos, Vec<usize>> = HashMap::new();
        if self.p.ball_server_resolution && !self.balls.is_empty() {
            for m in 0..self.mice.len() {
                if !self.mice[m].alive {
                    continue;
                }
                let start = start_pos.get(m).copied().unwrap_or(self.mice[m].pos);
                let cells = std::iter::once(start).chain(traveled.get(&m).into_iter().flatten().copied()).chain(std::iter::once(self.mice[m].pos));
                for q in cells {
                    let v = on_path.entry(q).or_default();
                    if v.last() != Some(&m) && !v.contains(&m) {
                        v.push(m);
                    }
                }
            }
        }
        for bi in 0..self.balls.len() {
            if !self.p.ball_server_resolution {
                self.ball_hits_local_123(bi, turn, &ball_cells[bi], &start_pos, &traveled);
                continue;
            }
            // armed state at this turn; a hit disarms it until N + ball_rearm
            if self.balls[bi].active_from > turn {
                continue;
            }
            // mice whose path this turn shares a cell with the ball's path, with
            // the index of the first shared cell along the ball's way
            let mut crossing: Vec<(usize, usize)> = Vec::new();
            for (k, (q, _)) in ball_cells[bi].iter().enumerate() {
                for &m in on_path.get(q).into_iter().flatten() {
                    // first shared cell along the ball's way, per mouse
                    if !crossing.iter().any(|&(_, x)| x == m) {
                        crossing.push((k, m));
                    }
                }
            }
            crossing.sort();
            if self.p.ball_single_hit {
                crossing.truncate(1);
            }
            let Some(&(first, _)) = crossing.first() else { continue };
            for &(k, m) in &crossing {
                self.damage_from_trap(m, self.p.ball_pct);
                let t = self.mice[m].team;
                self.teams[t].trap_hits += 1;
                self.teams[t].ball_hits += 1;
                let id = self.mice[m].id.clone();
                // CONFIRMED: the event's position is the cell of the collision
                // (seen equal to the mouse's end cell)
                let pos = ball_cells[bi][k].0;
                self.teams[t].last_trap_events.push(TrapEventDto { mouse_id: id.clone(), position: [pos.0, pos.1], kind: "ball".into() });
                self.events.push(Event { turn, kind: "ball", team: t, mouse: id, pos, value: 0 });
            }
            if self.p.ball_rearm > 0 {
                self.balls[bi].active_from = turn + self.p.ball_rearm;
            }
            if self.p.ball_stops_on_hit {
                let (q, d) = ball_cells[bi][first];
                self.balls[bi].pos = q;
                self.balls[bi].dir = d;
            }
        }
        self.reap(&nocredit, "ball", &mut results);

        // 8. pickup, exit
        let order: Vec<usize> = (0..self.mice.len()).filter(|&m| self.mice[m].alive).collect();
        for m in order {
            let pos = self.mice[m].pos;
            let equip: Vec<Item> = plan_of.get(&m).map(|&k| plans[k].equip.clone()).unwrap_or_default();
            self.pickup(m, pos, &equip);
            if self.grid.tile(pos) == Tile::Exit {
                let mouse = self.mice[m].clone();
                let t = mouse.team;
                let gain = self.p.score_per_mouse + self.p.score_per_coin * mouse.coins as i64;
                let team = &mut self.teams[t];
                team.score += gain;
                team.evacuated += 1;
                team.coins_delivered += mouse.coins;
                self.leave(m, Fate::Evacuated);
                self.events.push(Event { turn, kind: "evacuate", team: t, mouse: mouse.id.clone(), pos, value: gain });
            }
        }

        // results: steps, final positions
        let mut dash_len: HashMap<usize, usize> = HashMap::with_capacity(dashers.len());
        for (i, d) in &dashers {
            dash_len.entry(*i).or_insert(d.len());
        }
        let mut move_len: HashMap<usize, usize> = HashMap::with_capacity(movers.len());
        for (i, d) in &movers {
            move_len.entry(*i).or_insert(d.len());
        }
        for pl in &plans {
            let m = pl.m;
            let Some(r) = results.get_mut(&m) else { continue };
            let mouse = &self.mice[m];
            let reason = dash_reasons.get(&m).or(move_reasons.get(&m)).copied();
            if let Some(reason) = reason {
                if r.reason.is_empty() {
                    r.reason = reason.into();
                }
            }
            if pl.act == Act::Move || pl.act == Act::Dash {
                let done = if pl.act == Act::Dash {
                    dash_len.get(&m).copied().unwrap_or(0)
                } else {
                    move_len.get(&m).copied().unwrap_or(0)
                };
                r.steps = done as u32;
            }
            if !r.reason.is_empty() {
                r.completed = false;
            }
            r.position = [mouse.pos.0, mouse.pos.1];
            r.facing = mouse.facing.name().into();
            // movement outcome (steps, reason) and the mouse's fate are separate:
            // a path cut by a wall after the exit cell still evacuates
            r.alive = mouse.alive;
        }
        for (m, r) in results {
            let t = self.mice[m].team;
            self.teams[t].last_moves.push(r);
        }
        for t in &mut self.teams {
            t.last_moves.sort_by(|a, b| a.mouse_id.cmp(&b.mouse_id));
            t.last_outcomes.sort_by(|a, b| a.mouse_id.cmp(&b.mouse_id));
        }

        // expedition ends, penalties
        let end_count = self.alive_per_team();
        for t in 0..self.teams.len() {
            if start_count[t] > 0 && end_count[t] == 0 {
                self.close_expedition(t);
                self.teams[t].respawn_at = Some(turn + 1 + self.p.respawn_wait);
            }
        }

        // timers
        for m in 0..self.mice.len() {
            let in_spawn = self.grid.tile(self.mice[m].pos).is_spawn();
            let mouse = &mut self.mice[m];
            if !mouse.alive {
                continue;
            }
            if !mouse.left_spawn && !in_spawn {
                mouse.left_spawn = true;
                // CONFIRMED on the test server: the first /api/arena after the
                // exit turn shows immunityTurns 4, then 3, 2, 1, 0. The exit
                // turn counts as the first of the 5 (see params.rs).
                mouse.immunity = if self.p.immunity_exit_turn_counts {
                    self.p.immunity_turns.saturating_sub(1)
                } else {
                    self.p.immunity_turns
                };
            } else if mouse.immunity > 0 {
                mouse.immunity -= 1;
            }
        }
        let mut dist = vec![0u64; self.teams.len()];
        let mut best = vec![0u64; self.teams.len()];
        for m in &self.mice {
            if m.team < dist.len() {
                dist[m.team] += m.distance;
                best[m.team] = best[m.team].max(m.ring_run);
            }
        }
        for (t, team) in self.teams.iter_mut().enumerate() {
            team.distance = dist[t];
            team.ring_best = best[t];
        }

        self.turn += 1;
        if self.full {
            // regrowth
            let now = self.turn;
            let (due, keep): (Vec<Regrow>, Vec<Regrow>) = self.regrow.drain(..).partition(|r| r.at <= now);
            self.regrow = keep;
            for r in due {
                let pile = if r.cheese { &mut self.cheese } else { &mut self.coins };
                pile.entry(r.pos).or_insert(r.amount);
            }
            // respawn
            for t in 0..self.teams.len() {
                if let Some(at) = self.teams[t].respawn_at {
                    if at <= now && self.turn < self.p.turns {
                        self.spawn(t);
                    }
                }
            }
        }
        self.refresh_vision();
    }

    fn close_expedition(&mut self, t: usize) {
        let team = &mut self.teams[t];
        if team.exp_lost > 0 {
            let pen = self.p.penalty_rate.ceil_mul(team.score, team.exp_lost);
            team.score -= pen;
            team.penalties += pen;
        }
        team.exp_lost = 0;
    }

    fn pickup(&mut self, m: usize, pos: Pos, equip: &[Item]) {
        let cc = self.coin_cap(&self.mice[m]);
        let hc = self.cheese_cap(&self.mice[m]);
        let resource_respawn = self.p.resource_respawn;
        let turn = self.turn;
        if let Some(n) = self.coins.get_mut(&pos) {
            let take = (*n).min(cc.saturating_sub(self.mice[m].coins));
            self.mice[m].coins += take;
            *n -= take;
            if *n == 0 {
                self.coins.remove(&pos);
                if resource_respawn > 0 && self.full {
                    self.regrow.push(Regrow { at: turn + resource_respawn, pos, cheese: false, amount: take.max(1) });
                }
            }
        }
        if let Some(n) = self.cheese.get_mut(&pos) {
            let take = (*n).min(hc.saturating_sub(self.mice[m].cheese));
            self.mice[m].cheese += take;
            *n -= take;
            if *n == 0 {
                self.cheese.remove(&pos);
                if resource_respawn > 0 && self.full {
                    self.regrow.push(Regrow { at: turn + resource_respawn, pos, cheese: true, amount: take.max(1) });
                }
            }
        }
        if self.opaque_bags.contains(&pos) {
            // unknown contents: leave the bag, do not guess what was taken
        } else if let Some(mut bag) = self.bags.remove(&pos) {
            let cc = self.coin_cap(&self.mice[m]);
            let take = bag.coins.min(cc.saturating_sub(self.mice[m].coins));
            self.mice[m].coins += take;
            bag.coins -= take;
            let hc = self.cheese_cap(&self.mice[m]);
            let take = bag.cheese.min(hc.saturating_sub(self.mice[m].cheese));
            self.mice[m].cheese += take;
            bag.cheese -= take;
            for it in Item::ALL {
                if bag.items[it.idx()] > 0 && !self.mice[m].eq.has(it) {
                    bag.items[it.idx()] -= 1;
                    self.mice[m].eq.set(it, true);
                }
            }
            if !bag.is_empty() {
                self.bags.insert(pos, bag);
            }
        }
        if let Some(ground) = self.items.get_mut(&pos) {
            for it in Item::ALL {
                let k = it.idx();
                if ground[k] == 0 {
                    continue;
                }
                let worn = self.mice[m].eq.has(it);
                if !worn {
                    ground[k] -= 1;
                    self.mice[m].eq.set(it, true);
                } else if equip.contains(&it) {
                    // swap: the worn one is left here; identical kinds, so a no-op for state
                }
            }
            if ground.iter().all(|&n| n == 0) {
                self.items.remove(&pos);
            }
        }
        if self.mice[m].eq.belt {
            // capacity changed: nothing to drop, belt only raises limits
        }
    }

    /// End of round: unfinished expeditions pay for their losses so far.
    pub fn finish(&mut self) {
        for t in 0..self.teams.len() {
            self.close_expedition(t);
        }
    }
}
