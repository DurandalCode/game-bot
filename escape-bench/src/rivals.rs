//! Background opponents with archetypes and a strength distribution
//! (test-server-v2 population).
//!
//! The scoreboard of the training rounds (results/server-v2/site) shows about
//! 240–290 active teams a round, of very unequal strength: in rounds 20, 21
//! and 39 the median team killed 6–7 mice and lost 34–37, the top 13 % killed
//! 50 or more, about 10 % moved less than 2 000 cells in the whole round, and
//! almost every team fell into hidden traps (median 45 trap hits, 3 ball
//! deaths). The old rim crowd (bin/server_profile/crowd.rs) was 81–250 copies
//! of one hunter that knew every trap and never retreated.
//!
//! Every rival here is judge-side code (it reads `World`), but it uses only
//! what its own mice could know: their own state, the cells each of its mice
//! sees this turn (`World::vis`) and the enemies standing there, the walls of
//! the map (ASSUMPTION: real teams learn the maze as they go; a rival is
//! given the static walls, never hidden traps, coins it does not see, or
//! other teams' orders). Balls are visible on the wire, but rivals ignore
//! them. Evacuators and scouts descend a distance field to the exit: the
//! rules say where the exit is; the route through the maze is the given
//! walls (optimistic).
//!
//! Rivals are never ranked with the strategies under test; they are the
//! environment.
use crate::{
    api::MouseCmd,
    engine::{TeamCmd, World},
    model::{manhattan, Dir, Pos, Rng, Tile},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Archetype {
    /// never sends a command; its squads die to the spawn delay
    Afk,
    /// acts on a share of turns only (`activity`), otherwise waits
    Partial,
    /// roams the rim band, rarely attacks
    Wanderer,
    /// roams the band, dashes at enemies from the side or back
    Hunter,
    /// patrols the ring corridor next to the start rooms and hunts there
    RingPatrol,
    /// squad moves together toward enemies and focuses one target
    PvpGroup,
    /// chases and dashes at wounded enemies (hp <= 50) first
    WoundedChaser,
    /// dashes only when the hit kills
    Finisher,
    /// goes deep toward the centre, avoids fights
    Scout,
    /// picks up the coins it sees, then heads for the exit with them
    Collector,
    /// heads for the exit, takes coins on the way
    Evacuator,
    /// hunts on the rim, collects and evacuates when it carries coins
    Hybrid,
}

pub const ARCHETYPES: [Archetype; 12] = [
    Archetype::Afk,
    Archetype::Partial,
    Archetype::Wanderer,
    Archetype::Hunter,
    Archetype::RingPatrol,
    Archetype::PvpGroup,
    Archetype::WoundedChaser,
    Archetype::Finisher,
    Archetype::Scout,
    Archetype::Collector,
    Archetype::Evacuator,
    Archetype::Hybrid,
];

/// One share of a population: `weight` of the rival teams are `kind`, with a
/// skill drawn uniformly from `skill` and (for partial teams) an activity
/// drawn uniformly from `activity`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Share {
    pub kind: Archetype,
    pub weight: f64,
    #[serde(default = "default_skill")]
    pub skill: [f64; 2],
    #[serde(default = "default_activity")]
    pub activity: [f64; 2],
}

fn default_skill() -> [f64; 2] {
    [0.2, 0.9]
}
fn default_activity() -> [f64; 2] {
    [1.0, 1.0]
}

/// A population profile: the archetype mix of the rival teams and global
/// behaviour knobs (the calibration parameters).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub mix: Vec<Share>,
    #[serde(default)]
    pub tuning: Tuning,
    /// Elite layer: bench strategies (`lineup::NAMES`) that play unranked
    /// seats, `share` of all teams each. The scoreboard has 17-37 teams with
    /// 50+ points a round; archetypes alone give 3-5 (report.md).
    #[serde(default)]
    pub strategies: Vec<StrategyShare>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrategyShare {
    pub name: String,
    pub share: f64,
}

impl Profile {
    /// Strategy seats of the elite layer for `teams` teams on the map.
    pub fn elite(&self, teams: usize) -> Vec<String> {
        let mut out = Vec::new();
        for s in &self.strategies {
            for _ in 0..(s.share * teams as f64).round() as usize {
                out.push(s.name.clone());
            }
        }
        out
    }
}

/// Global knobs of the archetype behaviour. 1.0 = the archetype defaults.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    /// multiplies every archetype's chance to take an available dash
    pub eagerness: f64,
    /// multiplies the chance to run when hurt and cooling down
    pub retreat: f64,
    /// multiplies the chance to close in on a seen enemy
    pub chase: f64,
    /// roaming area of wanderers, hunters and collectors: BFS steps from the
    /// start rooms
    pub band_depth: u32,
    /// share of route replans that pick a goal in the deep band (`deep_depth`)
    pub deep_share: f64,
    pub deep_depth: u32,
    /// chance that a team of skill 0 also takes a 20 hp front hit (falls
    /// linearly to 0 at skill 1); skilled teams wait for side and back hits
    pub front: f64,
    /// dash chance of the non-hunting archetypes (wanderer, scout,
    /// collector, evacuator) when a target is in reach
    pub opportunist: f64,
    /// share of rival teams that join the round late, at a uniform turn in
    /// 1..=`late_until` (scoreboard: a quarter of the teams lose 21 mice or
    /// fewer in 900 turns)
    pub late_join: f64,
    pub late_until: u32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            eagerness: 1.0,
            retreat: 1.0,
            chase: 1.0,
            band_depth: 30,
            deep_share: 0.0,
            deep_depth: 120,
            front: 0.0,
            opportunist: 0.08,
            late_join: 0.0,
            late_until: 700,
        }
    }
}

fn share(kind: Archetype, weight: f64, skill: [f64; 2], activity: [f64; 2]) -> Share {
    Share { kind, weight, skill, activity }
}

/// Names accepted by `Profile::named`.
pub const PROFILES: [&str; 5] = ["server-v2", "hunters", "pvp-heavy", "passive", "evac-meta"];

impl Profile {
    /// Built-in mixes. `server-v2` is the calibrated one (see
    /// results/server-v2/report.md); the others bracket it for robustness.
    pub fn named(name: &str) -> Option<Profile> {
        use Archetype::*;
        let full = [1.0, 1.0];
        let mix = match name {
            // fitted on rounds 20 and 21 (calibration split; results/server-v2/
            // calibration/server-v2.json, search.py), checked on held-out rounds
            "server-v2" => vec![
                share(Afk, 0.096, [0.0, 0.0], [0.0, 0.0]),
                share(Partial, 0.385, [0.1, 0.5], [0.15, 0.6]),
                share(Wanderer, 0.802, [0.059, 0.459], [1.0, 1.0]),
                share(Scout, 0.121, [0.2, 0.7], [1.0, 1.0]),
                share(Collector, 0.151, [0.2, 0.7], [1.0, 1.0]),
                share(Evacuator, 0.03, [0.3, 0.8], [1.0, 1.0]),
                share(Hunter, 0.167, [0.1, 0.8], [1.0, 1.0]),
                share(RingPatrol, 0.111, [0.2, 0.9], [1.0, 1.0]),
                share(WoundedChaser, 0.07, [0.354, 0.954], [1.0, 1.0]),
                share(Finisher, 0.056, [0.3, 0.9], [1.0, 1.0]),
                share(PvpGroup, 0.083, [0.5, 1.0], [1.0, 1.0]),
                share(Hybrid, 0.07, [0.3, 0.8], [1.0, 1.0]),
            ],
            // close to the old crowd: everybody hunts the rim
            "hunters" => vec![share(Hunter, 1.0, [0.3, 0.6], full)],
            "pvp-heavy" => vec![
                share(Wanderer, 0.15, [0.2, 0.6], full),
                share(Hunter, 0.25, [0.5, 1.0], full),
                share(RingPatrol, 0.2, [0.5, 1.0], full),
                share(WoundedChaser, 0.15, [0.6, 1.0], full),
                share(Finisher, 0.1, [0.6, 1.0], full),
                share(PvpGroup, 0.15, [0.7, 1.0], full),
            ],
            "passive" => vec![
                share(Afk, 0.1, [0.0, 0.0], [0.0, 0.0]),
                share(Partial, 0.25, [0.1, 0.4], [0.1, 0.5]),
                share(Wanderer, 0.35, [0.1, 0.4], full),
                share(Scout, 0.1, [0.2, 0.6], full),
                share(Collector, 0.1, [0.2, 0.6], full),
                share(Hunter, 0.1, [0.2, 0.6], full),
            ],
            "evac-meta" => vec![
                share(Partial, 0.08, [0.1, 0.5], [0.2, 0.6]),
                share(Wanderer, 0.15, [0.1, 0.5], full),
                share(Scout, 0.12, [0.3, 0.8], full),
                share(Collector, 0.15, [0.3, 0.9], full),
                share(Evacuator, 0.15, [0.5, 1.0], full),
                share(Hunter, 0.15, [0.3, 0.8], full),
                share(RingPatrol, 0.08, [0.4, 0.9], full),
                share(PvpGroup, 0.06, [0.6, 1.0], full),
                share(Hybrid, 0.06, [0.4, 0.9], full),
            ],
            _ => return None,
        };
        let tuning = if name == "server-v2" {
            Tuning {
                eagerness: 2.394,
                retreat: 0.409,
                chase: 2.103,
                band_depth: 33,
                deep_share: 0.352,
                deep_depth: 120,
                front: 0.846,
                opportunist: 0.274,
                late_join: 0.226,
                late_until: 777,
            }
        } else {
            Tuning::default()
        };
        let strategies = if name == "server-v2" {
            let e = |n: &str, share: f64| StrategyShare { name: n.into(), share };
            vec![e("customs2", 0.024), e("customs21", 0.024), e("ring", 0.012), e("pack", 0.012)]
        } else {
            vec![]
        };
        Some(Profile { name: name.into(), mix, tuning, strategies })
    }

    /// A built-in name or a JSON file holding a `Profile`.
    pub fn load(spec: &str) -> Result<Profile, String> {
        if let Some(p) = Profile::named(spec) {
            return Ok(p);
        }
        let text = std::fs::read_to_string(spec).map_err(|e| format!("{spec}: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("{spec}: {e}"))
    }

    /// Assign archetypes to `n` teams: largest remainders, so the mix is
    /// exact up to rounding and does not depend on the rng.
    pub fn assign(&self, n: usize) -> Vec<usize> {
        let total: f64 = self.mix.iter().map(|s| s.weight.max(0.0)).sum();
        if total <= 0.0 || n == 0 {
            return vec![0; n];
        }
        let quota: Vec<f64> = self.mix.iter().map(|s| s.weight.max(0.0) / total * n as f64).collect();
        let mut count: Vec<usize> = quota.iter().map(|q| q.floor() as usize).collect();
        let mut rest: Vec<usize> = (0..quota.len()).collect();
        rest.sort_by(|&a, &b| (quota[b] - quota[b].floor()).total_cmp(&(quota[a] - quota[a].floor())).then(a.cmp(&b)));
        let mut left = n - count.iter().sum::<usize>();
        for k in rest {
            if left == 0 {
                break;
            }
            count[k] += 1;
            left -= 1;
        }
        count.iter().enumerate().flat_map(|(k, &c)| std::iter::repeat(k).take(c)).collect()
    }
}

/// One rival team's fixed traits.
#[derive(Clone, Debug, Serialize)]
pub struct Rival {
    pub team: usize,
    pub kind: Archetype,
    pub skill: f64,
    pub activity: f64,
    /// first turn the team plays (0 = from the start); the arena spawns it then
    pub join_at: u32,
}

/// Static fields shared by every rival.
struct Fields {
    /// BFS steps from the nearest start-room cell
    rim: Vec<u32>,
    /// BFS steps to the exit (u32::MAX unreachable or no exit)
    exit: Vec<u32>,
    /// floor cells 1..=8 steps from the rooms (ring corridor)
    ring: Vec<Pos>,
    /// floor cells 1..=band_depth steps from the rooms
    band: Vec<Pos>,
    /// floor cells band_depth..=deep_depth steps from the rooms
    deep: Vec<Pos>,
}

/// Reusable grid BFS with generation stamps (no per-search allocation of
/// grid-sized buffers).
struct Bfs {
    stamp: Vec<u32>,
    parent: Vec<u32>,
    gen: u32,
    queue: VecDeque<(u32, u16)>,
}

impl Bfs {
    fn new(n: usize) -> Bfs {
        Bfs { stamp: vec![0; n], parent: vec![0; n], gen: 0, queue: VecDeque::new() }
    }

    /// Shortest path (excluding `start`) to the first cell where `stop`
    /// holds, at most `max` steps, never entering a start zone from outside.
    fn path(&mut self, w: &World, start: Pos, max: u16, mut stop: impl FnMut(Pos) -> bool) -> Option<Vec<Pos>> {
        let g = &w.grid;
        let s = g.idx(start)?;
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.stamp.iter_mut().for_each(|x| *x = 0);
            self.gen = 1;
        }
        self.queue.clear();
        self.stamp[s] = self.gen;
        self.parent[s] = s as u32;
        self.queue.push_back((s as u32, 0));
        let width = g.w;
        while let Some((i, d)) = self.queue.pop_front() {
            let p = ((i as i32) % width, (i as i32) / width);
            if i as usize != s && stop(p) {
                let mut out = vec![p];
                let mut cur = i as usize;
                while self.parent[cur] as usize != s {
                    cur = self.parent[cur] as usize;
                    out.push(((cur as i32) % width, (cur as i32) / width));
                }
                out.reverse();
                return Some(out);
            }
            if d >= max {
                continue;
            }
            let here_spawn = g.tiles[i as usize].is_spawn();
            for dir in Dir::ALL {
                let n = dir.step(p);
                let Some(j) = g.idx(n) else { continue };
                let t = g.tiles[j];
                if self.stamp[j] == self.gen || !t.walkable() || (t.is_spawn() && !here_spawn) {
                    continue;
                }
                self.stamp[j] = self.gen;
                self.parent[j] = i;
                self.queue.push_back((j as u32, d + 1));
            }
        }
        None
    }
}

/// The rival teams of one match.
pub struct Population {
    pub profile: Profile,
    pub rivals: Vec<Rival>,
    fields: Fields,
    bfs: Bfs,
    routes: HashMap<usize, (Vec<Pos>, u32)>,
    rng: Rng,
}

struct Seen {
    /// alive enemy mice this mouse sees: (mouse index, position)
    enemies: Vec<usize>,
}

impl Population {
    /// `teams` are the team indices the rivals play, in order.
    pub fn new(w: &World, teams: &[usize], profile: Profile, seed: u64) -> Population {
        let mut rng = Rng::new(seed);
        let kinds = profile.assign(teams.len());
        // shuffle which seat gets which archetype (seats differ by start zone)
        let mut order: Vec<usize> = (0..teams.len()).collect();
        rng.shuffle(&mut order);
        let rivals = order
            .iter()
            .zip(teams)
            .map(|(&k, &team)| {
                let s = &profile.mix[kinds[k]];
                let skill = s.skill[0] + (s.skill[1] - s.skill[0]) * rng.f64();
                let activity = s.activity[0] + (s.activity[1] - s.activity[0]) * rng.f64();
                let tu = &profile.tuning;
                let join_at = if rng.f64() < tu.late_join { 1 + rng.below(tu.late_until.max(1) as usize) as u32 } else { 0 };
                Rival { team, kind: s.kind, skill, activity, join_at }
            })
            .collect();
        let rooms: Vec<Pos> = w.grid.spawns.iter().flatten().copied().collect();
        let rim = w.grid.bfs(&rooms);
        let exits: Vec<Pos> = (0..w.grid.tiles.len())
            .filter(|&i| w.grid.tiles[i] == Tile::Exit)
            .map(|i| ((i as i32) % w.grid.w, (i as i32) / w.grid.w))
            .collect();
        let exit = if exits.is_empty() { vec![u32::MAX; w.grid.tiles.len()] } else { w.grid.bfs(&exits) };
        let (mut ring, mut band, mut deep) = (Vec::new(), Vec::new(), Vec::new());
        let tu = profile.tuning.clone();
        for (i, &d) in rim.iter().enumerate() {
            if d == 0 || d == u32::MAX || w.grid.tiles[i] != Tile::Floor {
                continue;
            }
            let p = ((i as i32) % w.grid.w, (i as i32) / w.grid.w);
            if d <= 8 {
                ring.push(p);
            }
            if d <= tu.band_depth {
                band.push(p);
            } else if d <= tu.deep_depth {
                deep.push(p);
            }
        }
        Population {
            profile,
            rivals,
            fields: Fields { rim, exit, ring, band, deep },
            bfs: Bfs::new(w.grid.tiles.len()),
            routes: HashMap::new(),
            rng,
        }
    }

    /// Orders of every rival team, written into `cmds[team]`.
    pub fn decide(&mut self, w: &World, cmds: &mut [Option<TeamCmd>]) {
        // alive mice by team and by cell, once per turn
        let mut by_team: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut at: HashMap<Pos, Vec<usize>> = HashMap::new();
        for (i, m) in w.mice.iter().enumerate() {
            if m.alive {
                by_team.entry(m.team).or_default().push(i);
                at.entry(m.pos).or_default().push(i);
            }
        }
        for r in 0..self.rivals.len() {
            let rival = self.rivals[r].clone();
            let Some(mine) = by_team.get(&rival.team) else { continue };
            if rival.kind == Archetype::Afk || (rival.activity < 1.0 && self.rng.f64() >= rival.activity) {
                continue;
            }
            let cmd = self.team_orders(w, &rival, mine, &at);
            cmds[rival.team] = Some(cmd);
        }
    }

    fn team_orders(&mut self, w: &World, rival: &Rival, mine: &[usize], at: &HashMap<Pos, Vec<usize>>) -> TeamCmd {
        use Archetype::*;
        let range = w.p.dash_range as i32;
        let seen: Vec<Seen> = mine.iter().map(|&m| self.seen_enemies(w, m, at, range + 9)).collect();
        // squad focus: the weakest enemy any of them sees
        let focus = if rival.kind == PvpGroup {
            seen.iter().flat_map(|s| s.enemies.iter().copied()).filter(|&e| w.mice[e].immunity == 0).min_by_key(|&e| (w.mice[e].hp, e))
        } else {
            None
        };
        let mut cmd = TeamCmd::default();
        let mut ends: Vec<Pos> = Vec::new();
        let mut struck: HashMap<usize, i32> = HashMap::new();
        // recall a crippled remnant (only skilled group players do it)
        if mine.len() <= w.p.recall_threshold
            && matches!(rival.kind, PvpGroup | WoundedChaser | Finisher)
            && mine.iter().all(|&m| w.mice[m].hp <= 30)
            && self.rng.f64() < rival.skill * 0.5
        {
            cmd.recall = true;
            return cmd;
        }
        for (k, &m) in mine.iter().enumerate() {
            let me = &w.mice[m];
            let in_room = w.grid.tile(me.pos).is_spawn();
            if !in_room {
                // heal when hurt and carrying cheese
                if me.hp <= 50 && me.cheese > 0 && self.rng.f64() < rival.skill {
                    cmd.mice.push(MouseCmd { id: me.id.clone(), heal: Some(1), ..Default::default() });
                    ends.push(me.pos);
                    continue;
                }
                if let Some(order) = self.attack(w, rival, m, &seen[k].enemies, focus, &mut struck, range) {
                    ends.push(me.pos);
                    cmd.mice.push(order);
                    continue;
                }
            }
            let path = if in_room {
                self.bfs.path(w, me.pos, 12, |p| !w.grid.tile(p).is_spawn()).unwrap_or_default()
            } else {
                self.movement(w, rival, m, &seen[k].enemies)
            };
            let mut path: Vec<Pos> = path.into_iter().take(w.speed(me)).collect();
            while path.last().is_some_and(|e| ends.contains(e)) {
                path.pop();
            }
            match path.last() {
                Some(&end) => {
                    ends.push(end);
                    cmd.mice.push(MouseCmd { id: me.id.clone(), path: Some(path.iter().map(|q| [q.0, q.1]).collect()), ..Default::default() });
                }
                None => ends.push(me.pos),
            }
        }
        cmd
    }

    /// Enemies this mouse sees within `reach` (manhattan).
    fn seen_enemies(&self, w: &World, m: usize, at: &HashMap<Pos, Vec<usize>>, reach: i32) -> Seen {
        let me = &w.mice[m];
        let mut enemies = Vec::new();
        for &q in w.vis.get(m).map(Vec::as_slice).unwrap_or(&[]) {
            if manhattan(q, me.pos) > reach {
                continue;
            }
            if let Some(list) = at.get(&q) {
                enemies.extend(list.iter().copied().filter(|&e| w.mice[e].team != me.team));
            }
        }
        Seen { enemies }
    }

    /// A dash this archetype would take now, if any.
    fn attack(
        &mut self,
        w: &World,
        rival: &Rival,
        m: usize,
        enemies: &[usize],
        focus: Option<usize>,
        struck: &mut HashMap<usize, i32>,
        range: i32,
    ) -> Option<MouseCmd> {
        use Archetype::*;
        let me = &w.mice[m];
        if w.turn < me.dash_ready_at || enemies.is_empty() {
            return None;
        }
        let eager = match rival.kind {
            Afk | Partial => 0.15,
            Wanderer | Scout | Collector | Evacuator => self.profile.tuning.opportunist,
            Hunter | Hybrid => 0.5,
            RingPatrol => 0.6,
            WoundedChaser => 0.6,
            Finisher => 0.9,
            PvpGroup => 0.9,
        };
        // reaction: a weak team often misses its chance
        if self.rng.f64() >= eager * self.profile.tuning.eagerness * (0.35 + 0.65 * rival.skill) {
            return None;
        }
        let (fx, fy) = me.facing.delta();
        let mut best: Option<(i32, Vec<Pos>, usize)> = None;
        for &e in enemies {
            let t = &w.mice[e];
            if t.immunity > 0 || w.grid.tile(t.pos).is_spawn() || manhattan(t.pos, me.pos) > range + 1 {
                continue;
            }
            let dmg = if t.facing == me.facing {
                w.p.dmg_back
            } else if t.facing == me.facing.opposite() {
                w.p.dmg_front
            } else {
                w.p.dmg_side
            };
            let hp_left = t.hp - struck.get(&e).copied().unwrap_or(0);
            if hp_left <= 0 {
                continue; // already dead on paper from squadmates' dashes
            }
            let lethal = dmg >= hp_left && !t.eq.armor;
            let ok = match rival.kind {
                Finisher => lethal,
                WoundedChaser => lethal || t.hp <= 50 || dmg >= w.p.dmg_side,
                PvpGroup => focus.is_none_or(|f| f == e) || lethal,
                // a front hit costs the cooldown for 20 hp; weak teams take it anyway
                _ => lethal || dmg > w.p.dmg_front || self.rng.f64() < self.profile.tuning.front * (1.0 - rival.skill),
            };
            if !ok {
                continue;
            }
            let stop = (t.pos.0 - fx, t.pos.1 - fy);
            let path = if stop == me.pos {
                Some(vec![])
            } else {
                self.bfs.path(w, me.pos, range as u16, |p| p == stop)
            };
            let Some(mut path) = path else { continue };
            path.push(t.pos);
            let value = if lethal { 1000 } else { 0 } + dmg * 4 + (100 - t.hp) + t.coins as i32 * 20 - path.len() as i32;
            if best.as_ref().is_none_or(|b| value > b.0) {
                best = Some((value, path, e));
            }
        }
        let (_, path, e) = best?;
        let t = &w.mice[e];
        let dmg = if t.facing == me.facing { w.p.dmg_back } else if t.facing == me.facing.opposite() { w.p.dmg_front } else { w.p.dmg_side };
        *struck.entry(e).or_default() += dmg;
        Some(MouseCmd { id: me.id.clone(), path: Some(path.iter().map(|q| [q.0, q.1]).collect()), target: Some(t.id.clone()), ..Default::default() })
    }

    /// The next cells of an ordinary move for this archetype.
    fn movement(&mut self, w: &World, rival: &Rival, m: usize, enemies: &[usize]) -> Vec<Pos> {
        use Archetype::*;
        let me = &w.mice[m];
        let cooling = w.turn < me.dash_ready_at;
        // retreat: hurt, cooling down and an enemy close
        if me.hp <= 50 && cooling && self.rng.f64() < rival.skill * self.profile.tuning.retreat {
            let close: Vec<Pos> = enemies.iter().map(|&e| w.mice[e].pos).filter(|q| manhattan(*q, me.pos) <= 9).collect();
            if !close.is_empty() {
                if let Some(p) = self.retreat(w, m, &close) {
                    return p;
                }
            }
        }
        // chase: hunters close in on what they see
        let chases = matches!(rival.kind, Hunter | RingPatrol | PvpGroup | WoundedChaser | Finisher | Hybrid);
        if chases && !enemies.is_empty() && w.turn + 1 >= me.dash_ready_at && self.rng.f64() < (0.3 + 0.6 * rival.skill) * self.profile.tuning.chase {
            let pick = enemies
                .iter()
                .copied()
                .filter(|&e| w.mice[e].immunity == 0 && !w.grid.tile(w.mice[e].pos).is_spawn())
                .filter(|&e| rival.kind != WoundedChaser && rival.kind != Finisher || w.mice[e].hp <= 50)
                .min_by_key(|&e| (manhattan(w.mice[e].pos, me.pos), e));
            if let Some(e) = pick {
                let goal = w.mice[e].pos;
                if manhattan(goal, me.pos) > 2 {
                    if let Some(mut p) = self.bfs.path(w, me.pos, 14, |q| manhattan(q, goal) <= 2) {
                        p.truncate(w.speed(me));
                        self.routes.remove(&m);
                        return p;
                    }
                }
            }
        }
        // carriers and evacuators head for the exit
        let carrying = me.coins >= 3 || (me.coins > 0 && matches!(rival.kind, Evacuator));
        let evacuating = matches!(rival.kind, Evacuator) || (carrying && matches!(rival.kind, Collector | Hybrid | Evacuator));
        if matches!(rival.kind, Collector | Evacuator | Hybrid) && me.coins < w.p.carry_coins {
            let reach = if rival.kind == Evacuator { 3 } else { 10 };
            let visible: Vec<Pos> = w.vis.get(m).into_iter().flatten().copied().filter(|q| w.coins.contains_key(q) && manhattan(*q, me.pos) <= reach).collect();
            if !visible.is_empty() {
                if let Some(p) = self.bfs.path(w, me.pos, reach as u16 + 4, |q| visible.contains(&q)) {
                    self.routes.remove(&m);
                    return p;
                }
            }
        }
        if evacuating || rival.kind == Scout {
            if let Some(p) = self.descend(w, m, rival.kind == Scout) {
                return p;
            }
        }
        self.roam(w, rival, m)
    }

    /// Step down the exit field (`wander` adds random side steps).
    fn descend(&mut self, w: &World, m: usize, wander: bool) -> Option<Vec<Pos>> {
        let f = &self.fields.exit;
        let me = &w.mice[m];
        let mut cur = me.pos;
        let mut out = Vec::new();
        for _ in 0..w.speed(me) {
            let here = f[w.grid.idx(cur)?];
            let mut opts: Vec<(u32, Pos)> = Dir::ALL
                .iter()
                .map(|d| d.step(cur))
                .filter(|&n| w.grid.walkable(n) && !w.grid.tile(n).is_spawn())
                .filter_map(|n| w.grid.idx(n).map(|i| (f[i], n)))
                .filter(|&(d, n)| d != u32::MAX && !out.contains(&n))
                .collect();
            opts.sort();
            let pick = match opts.first() {
                Some(&(d, n)) if d < here => {
                    if wander && opts.len() > 1 && self.rng.f64() < 0.25 && opts[1].0 <= here {
                        opts[1].1
                    } else {
                        n
                    }
                }
                _ => break,
            };
            out.push(pick);
            cur = pick;
        }
        (!out.is_empty()).then_some(out)
    }

    /// Run from the given enemy cells: the reachable cell (within the speed)
    /// farthest from the nearest of them.
    fn retreat(&mut self, w: &World, m: usize, close: &[Pos]) -> Option<Vec<Pos>> {
        let me = &w.mice[m];
        let speed = w.speed(me) as i32;
        let mut best: Option<(i32, Vec<Pos>)> = None;
        for dy in -speed..=speed {
            for dx in -speed..=speed {
                let q = (me.pos.0 + dx, me.pos.1 + dy);
                if dx.abs() + dy.abs() > speed || !w.grid.walkable(q) || w.grid.tile(q).is_spawn() {
                    continue;
                }
                let gain = close.iter().map(|&c| manhattan(c, q)).min().unwrap_or(0);
                if best.as_ref().is_some_and(|b| b.0 >= gain) {
                    continue;
                }
                if let Some(p) = self.bfs.path(w, me.pos, speed as u16, |x| x == q) {
                    best = Some((gain, p));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Follow the current route; replan to a random goal of this archetype's
    /// area when it is stale, done or blocked.
    fn roam(&mut self, w: &World, rival: &Rival, m: usize) -> Vec<Pos> {
        let me = &w.mice[m];
        if let Some((path, since)) = self.routes.get_mut(&m) {
            if let Some(k) = path.iter().position(|&q| q == me.pos) {
                path.drain(..=k);
            }
            if !path.is_empty() && w.turn.saturating_sub(*since) < 40 && manhattan(path[0], me.pos) == 1 && w.grid.walkable(path[0]) {
                return path.clone();
            }
        }
        let deep = !self.fields.deep.is_empty()
            && rival.kind != Archetype::RingPatrol
            && self.rng.f64() < self.profile.tuning.deep_share;
        let area = match rival.kind {
            Archetype::RingPatrol => &self.fields.ring,
            _ if deep => &self.fields.deep,
            _ => &self.fields.band,
        };
        let limit = if deep { 90 } else { 40 };
        let mut found = None;
        if !area.is_empty() {
            for _ in 0..8 {
                let goal = area[self.rng.below(area.len())];
                if manhattan(goal, me.pos) > limit {
                    continue;
                }
                found = self.bfs.path(w, me.pos, limit as u16 + 30, |p| p == goal);
                if found.is_some() {
                    break;
                }
            }
        }
        let path = match found {
            Some(p) => p,
            None => {
                // back toward the rooms (the band) when lost deeper inside
                let rim = &self.fields.rim;
                let depth = self.profile.tuning.deep_depth.max(self.profile.tuning.band_depth);
                self.bfs.path(w, me.pos, 60, |p| w.grid.idx(p).is_some_and(|i| rim[i] <= depth)).unwrap_or_default()
            }
        };
        self.routes.insert(m, (path.clone(), w.turn));
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_is_exact_and_deterministic() {
        let p = Profile::named("server-v2").unwrap();
        let a = p.assign(250);
        assert_eq!(a.len(), 250);
        let afk = a.iter().filter(|&&k| p.mix[k].kind == Archetype::Afk).count();
        let total: f64 = p.mix.iter().map(|s| s.weight).sum();
        let want = p.mix.iter().find(|s| s.kind == Archetype::Afk).unwrap().weight / total * 250.0;
        assert!((afk as f64 - want).abs() <= 1.0, "{afk} vs {want}");
        assert_eq!(a, p.assign(250));
        for name in PROFILES {
            let q = Profile::named(name).unwrap();
            assert_eq!(q.assign(37).len(), 37, "{name}");
        }
    }

    #[test]
    fn profile_roundtrips_through_json() {
        let p = Profile::named("evac-meta").unwrap();
        let s = serde_json::to_string(&p).unwrap();
        let q: Profile = serde_json::from_str(&s).unwrap();
        assert_eq!(q.mix.len(), p.mix.len());
        assert!(s.contains("\"kind\":\"evacuator\""));
    }
}
