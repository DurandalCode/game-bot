//! Shadow: rebuild a World from one team's /api/arena (plus memory of the
//! map seen so far), apply the accepted command with the engine, and compare
//! the predicted squad with the next /api/arena, mouse by mouse.
//!
//! Enemies are assumed to wait (their commands are unknown). Map memory keeps
//! one of Unknown / Wall / Passage per cell with the turn it was seen; a newer
//! frame overrides, a late frame never does, a new roundId resets. Planning
//! uses `world_from` (never-seen cells are Unknown and not walkable). Replay
//! may use `world_hypothetical` (never-seen cells as floor).
//!
//! Fog is strict: a mismatch counts as explained by fog only when a concrete
//! cell or object that the shadow could not know is named as its witness.
//! First the shadow re-predicts the turn with what the next /api/arena
//! revealed (cells, spawn cells and traps from `moves[].reason`, the spawn
//! status of a mouse from its immunity, enemies' `walked`); if that fixes the
//! field, the revealed fact is the witness. Otherwise a few checks name a
//! concrete object (the ball event with the right damage, the teleport cell,
//! a visible enemy that could hit or block). A broad reason with no witness
//! goes to `fog_without_concrete_cause`, the rest is `unexplained`.
use crate::api::*;
use crate::engine::{TeamCmd, World};
use crate::map::Grid;
use crate::model::*;
use crate::params::Params;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Wall,
    Passage,
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    pub round_id: String,
    /// rounds already replaced by a newer one; their late frames are ignored
    pub finished_rounds: HashSet<String>,
    /// last observed state of each cell and the turn of that observation;
    /// a cell not in the map is Unknown
    pub tiles: HashMap<Pos, (Seen, u32)>,
    /// hidden traps revealed by trapEvents or by `moves[].reason`:
    /// pos -> (kind, fired at turn)
    pub traps: HashMap<Pos, (TrapKind, u32)>,
    pub exit: Option<Pos>,
    /// start-zone cells known so far (the API does not send them): cells of a
    /// fresh squad, cells an in-zone mouse stood on, and cells where the
    /// server cut a path with `reason "spawn"`
    pub spawn_cells: HashSet<Pos>,
    /// first turn each own mouse id was seen (for spawn-delay damage)
    pub first_seen: HashMap<String, u32>,
    /// own mice proven to be out of their start zone: immunity seen, or a
    /// path cut before a start zone (only a mouse outside is cut there)
    pub left_spawn: HashSet<String>,
    /// own mice known to stand in their start zone: a fresh squad, or a mouse
    /// the shadow saw leave it only by the immunity it got
    pub in_spawn: HashSet<String>,
    /// own mice of the previous frame of this round: an id that was absent
    /// there and now stands as a fresh squad has respawned (the server keeps
    /// mouse ids across the expeditions of a round)
    pub last_mice: HashSet<String>,
    pub max: Pos,
}

impl Memory {
    pub fn seen(&self, q: Pos) -> Option<Seen> {
        self.tiles.get(&q).map(|v| v.0)
    }

    fn note(&mut self, q: Pos, s: Seen, turn: u32) {
        let e = self.tiles.entry(q).or_insert((s, turn));
        // newer (or same-turn repeat) wins; a late frame does not overwrite
        if turn >= e.1 {
            *e = (s, turn);
        }
        self.max = (self.max.0.max(q.0), self.max.1.max(q.1));
    }

    /// Spawn status of an own mouse: Some(true) in its zone, Some(false) out,
    /// None unknown (the journal began after the squad appeared).
    pub fn spawn_status(&self, id: &str) -> Option<bool> {
        if self.left_spawn.contains(id) {
            Some(false)
        } else if self.in_spawn.contains(id) {
            Some(true)
        } else {
            None
        }
    }

    fn mark_left(&mut self, id: &str) {
        self.in_spawn.remove(id);
        self.left_spawn.insert(id.to_string());
    }

    /// Take in one frame. Returns false for a late frame of a round that has
    /// already been replaced (it must not reset or touch the current map).
    pub fn absorb(&mut self, a: &Arena) -> bool {
        if a.round_id != self.round_id {
            if self.finished_rounds.contains(&a.round_id) {
                return false;
            }
            // a new round: the old one is finished, the map starts empty
            let mut finished = std::mem::take(&mut self.finished_rounds);
            if !self.round_id.is_empty() {
                finished.insert(std::mem::take(&mut self.round_id));
            }
            *self = Memory { round_id: a.round_id.clone(), finished_rounds: finished, ..Default::default() };
        }
        for c in &a.cells {
            self.note((c[0], c[1]), Seen::Passage, a.turn_no);
        }
        for c in &a.walls {
            self.note((c[0], c[1]), Seen::Wall, a.turn_no);
        }
        // A fresh squad: every id is new and every mouse looks as the rules
        // say a squad appears (head up, empty pocket and slots, no immunity,
        // no move result yet). A journal that starts mid-expedition shows new
        // ids too, but not this picture; then the spawn status stays unknown.
        // The server keeps mouse ids across the expeditions of one round, so
        // a squad that comes back after the respawn pause has ids seen before:
        // it counts as new when none of its ids was on the previous frame.
        let new_ids = !a.mice.is_empty()
            && a.mice.iter().all(|m| !self.first_seen.contains_key(&m.id) || !self.last_mice.contains(&m.id));
        let pristine = a.mice.iter().all(|m| {
            m.facing == "up" && m.immunity_turns == 0 && m.pocket == Pocket::default() && m.equipment == EquipDto::default()
                && !a.moves.iter().any(|r| r.mouse_id == m.id)
        });
        let fresh = new_ids && pristine;
        for m in &a.mice {
            if fresh {
                // a new expedition: spawn delay counts from now, the mouse
                // stands in its (new) zone
                self.first_seen.insert(m.id.clone(), a.turn_no);
                self.left_spawn.remove(&m.id);
                self.in_spawn.insert(m.id.clone());
            } else {
                self.first_seen.entry(m.id.clone()).or_insert(a.turn_no);
            }
            if m.immunity_turns > 0 {
                self.mark_left(&m.id);
            }
            if self.in_spawn.contains(&m.id) {
                // still in the zone: the cell it stands on is part of it
                self.spawn_cells.insert((m.position[0], m.position[1]));
            }
            self.max = (self.max.0.max(m.position[0]), self.max.1.max(m.position[1]));
        }
        self.last_mice = a.mice.iter().map(|m| m.id.clone()).collect();
        if fresh {
            self.infer_room(a);
        }
        for e in &a.trap_events {
            let kind = match e.kind.as_str() {
                "hatch" => TrapKind::Hatch,
                "teleport" => TrapKind::Teleport,
                _ => continue,
            };
            // the event reports last turn's trigger; keep the latest one
            self.note_trap((e.position[0], e.position[1]), kind, a.turn_no.saturating_sub(1));
        }
        true
    }

    /// A fresh squad stands on scattered cells of its zone, so the cells it
    /// stands on leave holes. CONFIRMED geometry (test server): the zone is a
    /// closed 3×3 room plus a door corridor, and squads also stand on the
    /// corridor and one cell past it. The room is the fully visible 3×3 block
    /// of passages holding most of the squad; the corridor is the run of
    /// passages leaving the room between two walls. Without this the shadow
    /// cut a column leaving through a hole ("spawn", then "collision"): 18548
    /// turn 78. The squad's own cells stay zone cells as before.
    fn infer_room(&mut self, a: &Arena) {
        let passage = |q: Pos| a.cells.iter().any(|c| c[0] == q.0 && c[1] == q.1);
        let wall = |q: Pos| a.walls.iter().any(|c| c[0] == q.0 && c[1] == q.1);
        let squad: Vec<Pos> = a.mice.iter().map(|m| (m.position[0], m.position[1])).collect();
        let Some(&(sx, sy)) = squad.first() else { return };
        let mut best: Option<(usize, Pos)> = None;
        for y in sy - 4..=sy + 2 {
            for x in sx - 4..=sx + 2 {
                let cells = (0..9).map(|k| (x + k % 3, y + k / 3));
                if !cells.clone().all(passage) {
                    continue;
                }
                let held = squad.iter().filter(|q| (x..x + 3).contains(&q.0) && (y..y + 3).contains(&q.1)).count();
                if held >= 2 && best.map_or(true, |(n, _)| held > n) {
                    best = Some((held, (x, y)));
                }
            }
        }
        let Some((_, (x0, y0))) = best else { return };
        for k in 0..9 {
            self.spawn_cells.insert((x0 + k % 3, y0 + k / 3));
        }
        // the door: from the middle of each side, outward between two walls
        for (start, d) in [((x0 + 1, y0 - 1), (0, -1)), ((x0 + 1, y0 + 3), (0, 1)), ((x0 - 1, y0 + 1), (-1, 0)), ((x0 + 3, y0 + 1), (1, 0))] {
            let mut q: Pos = start;
            for _ in 0..3 {
                let sides = if d.0 == 0 { [(q.0 - 1, q.1), (q.0 + 1, q.1)] } else { [(q.0, q.1 - 1), (q.0, q.1 + 1)] };
                if !passage(q) || !sides.iter().all(|&s| wall(s)) {
                    break;
                }
                self.spawn_cells.insert(q);
                q = (q.0 + d.0, q.1 + d.1);
            }
        }
    }

    fn note_trap(&mut self, q: Pos, kind: TrapKind, fired: u32) {
        let e = self.traps.entry(q).or_insert((kind, fired));
        if fired >= e.1 {
            *e = (kind, fired);
        }
    }

    /// Learn from one transition `before` -> `after` (the next turn) what the
    /// server's move results reveal. Returns the facts that were new.
    pub fn learn_transition(&mut self, before: &Arena, cmd: Option<&Command>, after: &Arena) -> Vec<Fact> {
        let mut facts = Vec::new();
        if after.round_id != before.round_id || after.turn_no != before.turn_no + 1 {
            return facts;
        }
        self.learn_exit(before, after);
        for r in &after.moves {
            let Some(m) = before.mice.iter().find(|m| m.id == r.mouse_id) else { continue };
            let start = (m.position[0], m.position[1]);
            let steps = walked_path(cmd, &r.mouse_id);
            let ball = after.trap_events.iter().any(|e| e.mouse_id == r.mouse_id && e.kind == "ball");
            match r.reason.as_str() {
                // CONFIRMED: the path is cut before a start zone; only a mouse
                // outside any zone is cut there
                "spawn" => {
                    if let Some(&q) = steps.get(r.steps as usize) {
                        let q = (q[0], q[1]);
                        if self.spawn_cells.insert(q) {
                            facts.push(Fact::cell("spawn_cell_unknown", Some(&r.mouse_id), q));
                        }
                    }
                    if self.spawn_status(&r.mouse_id) != Some(false) {
                        self.mark_left(&r.mouse_id);
                    }
                }
                // CONFIRMED: `steps` counts the trap cell; a teleport leaves no
                // trapEvent. A trap under a standing mouse stops it at 0 steps.
                // Without the confirmed path (the POST timed out but the server
                // moved the mouse) a teleport cell is unknown; a hatch stops the
                // mouse on its cell, so the move result's position names it.
                "teleport" | "trap" if !ball && (r.steps == 0 || !steps.is_empty() || r.reason == "trap") => {
                    let kind = if r.reason == "teleport" { TrapKind::Teleport } else { TrapKind::Hatch };
                    let q = match r.steps {
                        0 => start,
                        _ if steps.is_empty() => (r.position[0], r.position[1]),
                        n => steps.get(n as usize - 1).map_or(start, |q| (q[0], q[1])),
                    };
                    if !self.traps.contains_key(&q) {
                        facts.push(Fact::cell(if kind == TrapKind::Teleport { "teleport_unknown" } else { "hatch_unknown" }, Some(&r.mouse_id), q));
                    }
                    self.note_trap(q, kind, before.turn_no);
                }
                _ => {}
            }
        }
        facts
    }

    /// HEURISTIC for live data (the API has no evacuation flag): a mouse that
    /// left the map without dying, being recalled or hitting a trap ended on the
    /// exit. Its move may still carry a truncation reason (a wall after the exit).
    /// The local engine exposes the fate directly (`obs::LocalView::outcomes`).
    pub fn learn_exit(&mut self, before: &Arena, after: &Arena) {
        let trapped: HashSet<&str> = after.trap_events.iter().map(|e| e.mouse_id.as_str()).collect();
        for r in &after.moves {
            let gone_quietly = !matches!(r.reason.as_str(), "dead" | "recalled" | "trap" | "teleport" | "invalid");
            if !r.alive && gone_quietly && r.action != "recall" && !trapped.contains(r.mouse_id.as_str())
                && before.mice.iter().any(|m| m.id == r.mouse_id)
            {
                self.exit = Some((r.position[0], r.position[1]));
            }
        }
    }
}

/// Cells a mouse's command walks (for a dash: without the target cell).
fn walked_path(cmd: Option<&Command>, id: &str) -> Vec<P2> {
    let Some(c) = cmd.and_then(|c| c.mice.iter().find(|c| c.id == id)) else { return vec![] };
    let mut path = c.path.clone().unwrap_or_default();
    if c.target.is_some() {
        path.pop();
    }
    path
}

/// World for planning: never-seen cells are Unknown (not walkable).
pub fn world_from(a: &Arena, mem: &Memory, p: &Params) -> World {
    build_world(a, mem, p, Tile::Unknown)
}

/// World for replay only: never-seen cells are assumed floor. Predictions
/// that depend on such cells are hypotheses, not confirmed routes.
pub fn world_hypothetical(a: &Arena, mem: &Memory, p: &Params) -> World {
    build_world(a, mem, p, Tile::Floor)
}

fn build_world(a: &Arena, mem: &Memory, p: &Params, unknown: Tile) -> World {
    let mx = a.enemy.iter().chain(&a.mice).fold(mem.max, |acc, m| (acc.0.max(m.position[0]), acc.1.max(m.position[1])));
    let w = mx.0.max(1) + 30;
    let h = mx.1.max(1) + 30;
    let mut tiles = vec![unknown; (w * h) as usize];
    for (&q, &(s, _)) in &mem.tiles {
        if q.0 >= 0 && q.1 >= 0 && q.0 < w && q.1 < h {
            tiles[(q.1 * w + q.0) as usize] = match s {
                Seen::Wall => Tile::Wall,
                Seen::Passage => Tile::Floor,
            };
        }
    }
    for &q in &mem.spawn_cells {
        if q.0 >= 0 && q.1 >= 0 && q.0 < w && q.1 < h {
            tiles[(q.1 * w + q.0) as usize] = Tile::Spawn(0);
        }
    }
    if let Some(q) = mem.exit {
        tiles[(q.1 * w + q.0) as usize] = Tile::Exit;
    }
    let grid = Grid { w, h, tiles, center: mem.exit.unwrap_or((w / 2, h / 2)), radius: w / 2, outer_ring: -10, mid_ring: -10, spawns: vec![] };
    let mut world = World::new(p.clone(), grid, 1, a.round_id.clone());
    world.full = false;
    world.turn = a.turn_no;
    world.add_team("self", "self");
    let mut team_of: BTreeMap<String, usize> = BTreeMap::new();
    let push = |world: &mut World, d: &MouseDto, team: usize, left: bool| {
        let pos = (d.position[0], d.position[1]);
        let in_spawn = world.grid.tile(pos).is_spawn();
        world.mice.push(Mouse {
            id: d.id.clone(),
            team,
            pos,
            facing: Dir::parse(&d.facing).unwrap_or(Dir::Up),
            hp: d.hp,
            coins: d.pocket.coins,
            cheese: d.pocket.cheese,
            eq: Equipment { boots: d.equipment.boots > 0, belt: d.equipment.belt > 0, armor: d.equipment.armor > 0, cap: d.equipment.cap > 0 },
            dash_ready_at: a.turn_no + d.dash_cooldown,
            immunity: d.immunity_turns,
            left_spawn: left || !in_spawn || d.immunity_turns > 0,
            spawned_at: *mem.first_seen.get(&d.id).unwrap_or(&a.turn_no),
            alive: true,
            trail: vec![pos],
            distance: 0,
            ring_run: 0,
        });
    };
    for d in &a.mice {
        // a mouse known to be in its zone stands on a zone cell; a mouse whose
        // status is unknown is taken as outside (a wrong guess shows up as an
        // immunity or hp mismatch that the revealed status then explains)
        let status = mem.spawn_status(&d.id);
        if status == Some(true) && d.immunity_turns == 0 {
            world.grid.set((d.position[0], d.position[1]), Tile::Spawn(0));
        }
        push(&mut world, d, 0, status == Some(false));
    }
    for d in &a.enemy {
        let tid = d.team_id.clone().unwrap_or_else(|| "enemy".into());
        let t = *team_of.entry(tid.clone()).or_insert_with(|| world.add_team(&tid, &tid));
        push(&mut world, d, t, true);
    }
    // vision: only what dash validity needs (who sees which enemy)
    world.vis = vec![Vec::new(); world.mice.len()];
    for e in &a.enemy {
        for viewer in e.seen_by.iter().flatten() {
            if let Some(i) = a.mice.iter().position(|m| &m.id == viewer) {
                world.vis[i].push((e.position[0], e.position[1]));
            }
        }
    }
    for c in &a.coins {
        world.coins.insert((c.position[0], c.position[1]), c.amount_or_one());
    }
    for c in &a.cheese {
        world.cheese.insert((c.position[0], c.position[1]), c.amount_or_one());
    }
    for (list, it) in [(&a.boots, Item::Boots), (&a.belts, Item::Belt), (&a.armors, Item::Armor), (&a.caps, Item::Cap)] {
        for q in list {
            world.items.entry((q[0], q[1])).or_insert([0; 4])[it.idx()] += 1;
        }
    }
    for b in &a.bags {
        // contents are hidden: unknown, not proven empty
        let q = (b.position[0], b.position[1]);
        world.bags.insert(q, Bag::default());
        world.opaque_bags.insert(q);
    }
    for b in &a.traps {
        world.balls.push(Ball {
            pos: (b.position[0], b.position[1]),
            dir: Dir::parse(&b.facing).unwrap_or(Dir::Up),
            active_from: if b.active { 0 } else { a.turn_no + 1 },
        });
    }
    for (&pos, &(kind, fired)) in &mem.traps {
        world.traps.push(StaticTrap { kind, pos, active_from: fired + p.trap_rearm });
    }
    world
}

/// Predicted next observation of the own squad.
pub fn predict(a: &Arena, mem: &Memory, cmd: &Command, p: &Params) -> (Arena, World) {
    predict_with(a, mem, cmd, &[], p)
}

/// Like `predict`, with commands for some enemies (reconstructed afterwards
/// from their `walked`).
fn predict_with(a: &Arena, mem: &Memory, cmd: &Command, enemy_cmds: &[MouseCmd], p: &Params) -> (Arena, World) {
    let mut w = world_hypothetical(a, mem, p);
    let mut cmds: Vec<Option<TeamCmd>> = vec![None; w.teams.len()];
    cmds[0] = Some(TeamCmd { recall: cmd.recall, mice: cmd.mice.clone() });
    for c in enemy_cmds {
        if let Some(m) = w.mice.iter().find(|m| m.id == c.id) {
            cmds[m.team].get_or_insert_with(TeamCmd::default).mice.push(c.clone());
        }
    }
    w.step(&cmds);
    let mut out = Arena { round_id: a.round_id.clone(), turn_no: w.turn, ..Default::default() };
    for m in w.mice.iter().filter(|m| m.alive && m.team == 0) {
        out.mice.push(crate::obs::mouse_dto(&w, m, false, vec![]));
    }
    out.moves = w.teams[0].last_moves.clone();
    out.trap_events = w.teams[0].last_trap_events.clone();
    (out, w)
}

/// A concrete thing the shadow did not know before the turn: a cell, a trap,
/// a mouse's spawn status, an enemy's move.
#[derive(Clone, Debug)]
pub struct Fact {
    pub kind: &'static str,
    /// the own mouse this fact is about, if any
    pub mouse: Option<String>,
    /// cells the fact is located at
    pub cells: Vec<Pos>,
    pub witness: Value,
}

impl Fact {
    fn cell(kind: &'static str, mouse: Option<&str>, q: Pos) -> Fact {
        Fact { kind, mouse: mouse.map(str::to_string), cells: vec![q], witness: json!({"cell": [q.0, q.1]}) }
    }
}

/// What the next /api/arena revealed, applied to a copy of the memory and of
/// the observation: the input of the counterfactual prediction.
struct Revealed {
    mem: Memory,
    before: Arena,
    enemy_cmds: Vec<MouseCmd>,
    facts: Vec<Fact>,
}

fn reveal(before: &Arena, mem: &Memory, cmd: &Command, after: &Arena, p: &Params) -> Revealed {
    let mut m2 = mem.clone();
    let mut facts = Vec::new();
    // cells first seen in the next frame
    for (list, s) in [(&after.cells, Seen::Passage), (&after.walls, Seen::Wall)] {
        for c in list {
            let q = (c[0], c[1]);
            if mem.seen(q).is_none() {
                m2.note(q, s, before.turn_no);
                let kind = if s == Seen::Wall { "unseen_cell_was_wall" } else { "unseen_cell_was_floor" };
                facts.push(Fact::cell(kind, None, q));
            }
        }
    }
    let learned = m2.learn_transition(before, Some(cmd), after);
    for f in learned.iter().filter(|f| matches!(f.kind, "teleport_unknown" | "hatch_unknown")) {
        // it fired during this turn, so it was armed when the turn began
        if let Some(t) = m2.traps.get_mut(&f.cells[0]) {
            t.1 = before.turn_no.saturating_sub(p.trap_rearm);
        }
    }
    facts.extend(learned);
    // spawn status the next frame proves
    let im_exit = p.immunity_turns.saturating_sub(1);
    for m in &before.mice {
        let Some(am) = after.mice.iter().find(|x| x.id == m.id) else { continue };
        let start = (m.position[0], m.position[1]);
        let status = mem.spawn_status(&m.id);
        if m.immunity_turns == 0 && am.immunity_turns == im_exit && im_exit > 0 && status != Some(true) {
            // it left its zone this very turn, so it stood in one
            m2.left_spawn.remove(&m.id);
            m2.in_spawn.insert(m.id.clone());
            m2.spawn_cells.insert(start);
            facts.push(Fact::cell("spawn_status_unknown", Some(&m.id), start));
        } else if status == Some(true) && am.immunity_turns == 0 {
            // still in its zone after moving: it never left (a zone cannot be
            // entered again), so every cell it walked belongs to the zone
            let end = (am.position[0], am.position[1]);
            let steps = after.moves.iter().find(|r| r.mouse_id == m.id).map_or(0, |r| r.steps as usize);
            let walked: Vec<Pos> = walked_path(Some(cmd), &m.id).iter().take(steps).map(|q| (q[0], q[1])).chain([end]).collect();
            for q in walked {
                if m2.spawn_cells.insert(q) {
                    facts.push(Fact::cell("spawn_cell_unknown", Some(&m.id), q));
                }
            }
        } else if status.is_none() && m.hp - am.hp == (p.max_hp * p.spawn_dmg_pct + 99) / 100 {
            // spawn-delay damage on a mouse whose status was unknown
            m2.in_spawn.insert(m.id.clone());
            m2.spawn_cells.insert(start);
            facts.push(Fact::cell("spawn_status_unknown", Some(&m.id), start));
        }
    }
    // enemies whose move is known from their `walked`
    let mut b2 = before.clone();
    let mut enemy_cmds = Vec::new();
    for e in &after.enemy {
        let Some(walked) = e.walked.as_ref().filter(|w| !w.is_empty()) else { continue };
        let dashed = e.dash_cooldown + 1 == p.dash_cooldown;
        if dashed {
            continue; // a dash target is not known
        }
        let (start, path) = match before.enemy.iter().find(|x| x.id == e.id) {
            Some(b) if b.position == walked[0] => (b.position, walked[1..].to_vec()),
            Some(b) if walked.len() == 4 && manhattan((b.position[0], b.position[1]), (walked[0][0], walked[0][1])) == 1 => {
                (b.position, walked.clone())
            }
            Some(_) => continue,
            None if walked.len() < 4 => {
                let mut d = e.clone();
                d.position = walked[0];
                b2.enemy.push(d);
                (walked[0], walked[1..].to_vec())
            }
            None => continue,
        };
        if path.is_empty() {
            continue;
        }
        let mut cells: Vec<Pos> = vec![(start[0], start[1])];
        cells.extend(path.iter().map(|q| (q[0], q[1])));
        facts.push(Fact { kind: "enemy_moved", mouse: None, cells, witness: json!({"enemy": e.id, "walked": walked}) });
        enemy_cmds.push(MouseCmd { id: e.id.clone(), path: Some(path), ..Default::default() });
    }
    Revealed { mem: m2, before: b2, enemy_cmds, facts }
}

#[derive(Default, Debug)]
pub struct FieldScore {
    pub checked: u64,
    pub matched: u64,
    /// mismatches explained by a concrete unseen cell or object, by cause
    pub explained: BTreeMap<&'static str, u64>,
    /// mismatches only a broad blind spot covers (no witness), by cause
    pub unspecific: BTreeMap<&'static str, u64>,
    pub unexplained: u64,
    pub examples: Vec<Value>,
    pub unspecific_examples: Vec<Value>,
    /// up to two witnesses per concrete cause
    pub witnesses: BTreeMap<&'static str, Vec<Value>>,
}

#[derive(Default, Debug)]
pub struct ApiScore {
    pub checked: u64,
    pub matched: u64,
    pub examples: Vec<Value>,
}

#[derive(Default, Debug)]
pub struct Report {
    pub pairs: u64,
    pub skipped: u64,
    /// why transitions were not checked
    pub skipped_reasons: BTreeMap<&'static str, u64>,
    pub skipped_examples: Vec<Value>,
    pub fields: BTreeMap<String, FieldScore>,
    /// `POST /api/move` replies (raw journals only): our validation vs the server's
    pub api: ApiScore,
}

enum Verdict {
    Concrete(&'static str, Value),
    Unspecific(&'static str),
    Unexplained,
}

/// Everything the judge needs about one own mouse in one transition.
struct Case<'a> {
    m: &'a MouseDto,
    path: Vec<Pos>,
    before: &'a Arena,
    after: &'a Arena,
    mem: &'a Memory,
    rev: &'a Revealed,
    pm2: Option<&'a MouseDto>,
    am: Option<&'a MouseDto>,
    ar: Option<&'a MoveResult>,
    p: &'a Params,
    /// the concrete verdict on this mouse's position, if it was wrong: the
    /// fields that follow from the end cell (loot, slots, speed, head) share it
    moved_by: Option<(&'static str, Value)>,
}

const MOVE_FIELDS: [&str; 5] = ["position", "facing", "moves.steps", "moves.reason", "moves.completed"];

impl Case<'_> {
    fn start(&self) -> Pos {
        (self.m.position[0], self.m.position[1])
    }

    /// The revealed fact that names this mouse or lies on its way.
    fn witness(&self) -> Option<&Fact> {
        let id = Some(&self.m.id);
        let mut way: Vec<Pos> = vec![self.start()];
        way.extend(&self.path);
        if let Some(am) = self.am {
            way.push((am.position[0], am.position[1]));
        }
        let near = |q: &Pos| way.iter().any(|w| manhattan(*w, *q) <= 1);
        self.rev.facts.iter().find(|f| f.mouse.as_ref() == id)
            .or_else(|| self.rev.facts.iter().find(|f| f.mouse.is_none() && f.kind != "enemy_moved" && f.cells.iter().any(|q| way.contains(q))))
            .or_else(|| self.rev.facts.iter().find(|f| f.kind == "enemy_moved" && f.cells.iter().any(near)))
    }

    fn ball_event(&self) -> Option<&TrapEventDto> {
        self.after.trap_events.iter().find(|e| e.mouse_id == self.m.id && e.kind == "ball")
    }

    /// A visible enemy that could have dashed into this mouse this turn: its
    /// dash is ready, the cell from which this mouse is right ahead of its
    /// head (a dash keeps the head) is within boosted range, and the hit from
    /// that side is one of `damages` (any side if empty). The nearest wins.
    fn possible_attacker(&self, damages: &[i32]) -> Option<&MouseDto> {
        let reach = (self.p.dash_boosted_range + self.p.boots_bonus) as i32;
        let target_facing = Dir::parse(&self.m.facing).unwrap_or(Dir::Up);
        self.rev.before.enemy.iter()
            .filter(|e| e.dash_cooldown == 0)
            .filter_map(|e| {
                let f = Dir::parse(&e.facing)?;
                let (dx, dy) = f.delta();
                let stop = (self.start().0 - dx, self.start().1 - dy);
                let dmg = if f == target_facing {
                    self.p.dmg_back
                } else if f == target_facing.opposite() {
                    self.p.dmg_front
                } else {
                    self.p.dmg_side
                };
                let d = manhattan((e.position[0], e.position[1]), stop);
                (d <= reach && (damages.is_empty() || damages.contains(&dmg))).then_some((d, e))
            })
            .min_by_key(|(d, _)| *d)
            .map(|(_, e)| e)
    }

    /// An enemy seen before or after the turn on or next to this mouse's way.
    fn enemy_on_way(&self) -> Option<(&MouseDto, Pos)> {
        let mut way: Vec<Pos> = vec![self.start()];
        way.extend(&self.path);
        let cells = |e: &MouseDto| {
            let mut v = vec![(e.position[0], e.position[1])];
            v.extend(e.walked.iter().flatten().map(|q| (q[0], q[1])));
            v
        };
        self.before.enemy.iter().chain(&self.after.enemy).find_map(|e| {
            cells(e).into_iter().find(|q| way.iter().any(|w| manhattan(*w, *q) <= 1)).map(|q| (e, q))
        })
    }

    fn judge(&self, field: &str, fixed_by_revealed: bool) -> Verdict {
        if fixed_by_revealed {
            return match self.witness() {
                Some(f) => Verdict::Concrete(f.kind, f.witness.clone()),
                None => Verdict::Unspecific("revealed_without_witness"),
            };
        }
        let hp_field = matches!(field, "hp" | "alive" | "equipment" | "moves.reason" | "moves.completed");
        let ball_dmg = (self.p.max_hp * self.p.ball_pct + 99) / 100;
        // a ball hit reported in trapEvents with the damage a ball does
        if let (true, Some(ev)) = (hp_field, self.ball_event()) {
            let base = self.pm2.map_or(self.m.hp, |x| x.hp);
            let ok = match (field, self.am) {
                ("hp", Some(am)) => base - am.hp == ball_dmg,
                ("equipment", Some(am)) => am.equipment.cap < self.m.equipment.cap,
                (_, None) => base <= ball_dmg,
                ("moves.reason" | "moves.completed", Some(_)) => self.ar.is_some_and(|r| r.reason.is_empty()),
                _ => false,
            };
            if ok {
                return Verdict::Concrete("ball_hit", json!({"event_cell": ev.position}));
            }
        }
        // a teleport sends the mouse to a random cell within its radius
        if let (Some(r), Some(am)) = (self.ar, self.am) {
            if r.reason == "teleport" && matches!(field, "position" | "facing") {
                let steps = &self.path;
                let trap = match r.steps {
                    0 => self.start(),
                    n => steps.get(n as usize - 1).copied().unwrap_or(self.start()),
                };
                let (dx, dy) = (am.position[0] - trap.0, am.position[1] - trap.1);
                let rad = self.p.teleport_radius;
                if dx * dx + dy * dy <= rad * rad && (field == "position" || self.pm2.is_some_and(|x| x.facing == am.facing)) {
                    return Verdict::Concrete("teleport_destination", json!({"trap_cell": [trap.0, trap.1], "landed": am.position}));
                }
            }
        }
        // a hit from a visible enemy able to dash here, with a damage the rules allow
        if matches!(field, "hp" | "alive" | "equipment") && self.m.immunity_turns == 0 {
            let base = self.pm2.map_or(self.m.hp, |x| x.hp);
            let hit_sizes = [self.p.dmg_front, self.p.dmg_side, self.p.dmg_back];
            let fits = match (field, self.am) {
                ("hp", Some(am)) => sums_of(&hit_sizes, base - am.hp),
                ("equipment", Some(am)) => am.equipment.armor < self.m.equipment.armor,
                (_, None) => self.ar.is_none_or(|r| r.reason == "dead"),
                _ => false,
            };
            // a single hit must match the side it came from
            let single: Vec<i32> = match (field, self.am) {
                ("hp", Some(am)) if hit_sizes.contains(&(base - am.hp)) => vec![base - am.hp],
                _ => vec![],
            };
            if fits {
                if let Some(e) = self.possible_attacker(&single) {
                    return Verdict::Concrete("enemy_dash", json!({"enemy": e.id, "at": e.position, "facing": e.facing}));
                }
            }
        }
        // a contest for an end cell with an enemy seen next to the way
        if MOVE_FIELDS.contains(&field) && self.ar.is_some_and(|r| r.reason == "collision") {
            if let Some((e, q)) = self.enemy_on_way() {
                return Verdict::Concrete("enemy_collision", json!({"enemy": e.id, "cell": [q.0, q.1]}));
            }
            // ... or with a mouse on the next cell of the way, a cell the team
            // did not see when the turn began and that holds no visible mouse now
            if let Some(&q) = self.ar.and_then(|r| self.path.get(r.steps as usize)) {
                let p2 = [q.0, q.1];
                let seen_empty_after = self.after.cells.contains(&p2)
                    && !self.after.enemy.iter().chain(&self.after.mice).any(|x| x.position == p2);
                if !self.before.cells.contains(&p2) && !seen_empty_after {
                    return Verdict::Concrete("collision_at_unseen_cell", json!({"cell": p2}));
                }
            }
        }
        // the path stopped right before a cell nobody has seen yet
        if MOVE_FIELDS.contains(&field) {
            if let Some(r) = self.ar {
                if let Some(&q) = self.path.get(r.steps as usize) {
                    if self.rev.mem.seen(q).is_none() && r.steps < self.path.len() as u32 {
                        return Verdict::Concrete("path_cell_unseen", json!({"cell": [q.0, q.1]}));
                    }
                }
            }
        }
        // a field that follows from where the mouse ended up
        if matches!(field, "pocket" | "equipment" | "speed" | "facing") {
            if let Some((kind, w)) = &self.moved_by {
                return Verdict::Concrete(kind, json!({"follows_position": w}));
            }
        }
        // loot on a cell the team did not see
        if matches!(field, "pocket" | "equipment" | "speed") {
            if let Some(am) = self.am {
                let end = am.position;
                if let Some(b) = self.before.bags.iter().find(|b| b.position == end) {
                    return Verdict::Concrete("hidden_bag", json!({"bag": b.position}));
                }
                if !self.before.cells.contains(&end) {
                    return Verdict::Concrete("loot_cell_unseen", json!({"cell": end}));
                }
            }
        }
        // left the map quietly: the exit, whose cell was not known
        if field == "alive" && self.am.is_none() {
            if let Some(r) = self.ar {
                let quiet = !matches!(r.reason.as_str(), "dead" | "recalled" | "trap" | "teleport" | "invalid") && self.ball_event().is_none();
                if quiet && self.mem.exit != Some((r.position[0], r.position[1])) {
                    return Verdict::Concrete("exit_cell_unknown", json!({"cell": r.position}));
                }
            }
        }
        match self.broad_cause() {
            Some(c) => Verdict::Unspecific(c),
            None => Verdict::Unexplained,
        }
    }

    /// The old blind spots: true often enough, but they name nothing.
    fn broad_cause(&self) -> Option<&'static str> {
        let start = self.start();
        if self.after.trap_events.iter().any(|e| e.mouse_id == self.m.id) {
            return Some("trap_event");
        }
        if self.path.iter().any(|&q| self.mem.seen(q).is_none()) {
            return Some("path_through_unknown");
        }
        if self.before.enemy.iter().any(|e| manhattan((e.position[0], e.position[1]), start) <= 13) {
            return Some("enemy_in_view");
        }
        if self.mem.spawn_status(&self.m.id).is_none() {
            return Some("spawn_extent_unknown");
        }
        if !self.before.traps.is_empty() {
            return Some("ball_in_view");
        }
        if self.ar.is_some_and(|r| r.reason == "collision") {
            return Some("collision_with_unseen");
        }
        let hurt = match (self.pm2, self.am) {
            (Some(p), Some(a)) => a.hp < p.hp || a.equipment.armor < p.equipment.armor,
            // gone without a move result (no command) or killed
            (_, None) => self.ar.is_none_or(|r| r.reason == "dead"),
            _ => false,
        };
        if hurt {
            return Some("unseen_attacker");
        }
        None
    }
}

/// Can `total` be written as a sum of the given hit sizes (at most 4 hits)?
fn sums_of(sizes: &[i32], total: i32) -> bool {
    fn go(sizes: &[i32], left: i32, hits: u32) -> bool {
        left == 0 || (hits > 0 && left > 0 && sizes.iter().any(|&s| go(sizes, left - s, hits - 1)))
    }
    total > 0 && go(sizes, total, 4)
}

impl Report {
    fn note(&mut self, field: &str, ok: bool, verdict: impl FnOnce() -> Verdict, ctx: impl FnOnce() -> Value) {
        let f = self.fields.entry(field.into()).or_default();
        f.checked += 1;
        if ok {
            f.matched += 1;
            return;
        }
        match verdict() {
            Verdict::Concrete(kind, w) => {
                *f.explained.entry(kind).or_default() += 1;
                let ws = f.witnesses.entry(kind).or_default();
                if ws.len() < 2 {
                    let mut c = ctx();
                    c["witness"] = w;
                    ws.push(c);
                }
            }
            Verdict::Unspecific(kind) => {
                *f.unspecific.entry(kind).or_default() += 1;
                if f.unspecific_examples.len() < 5 {
                    let mut c = ctx();
                    c["broad_cause"] = json!(kind);
                    f.unspecific_examples.push(c);
                }
            }
            Verdict::Unexplained => {
                f.unexplained += 1;
                if f.examples.len() < 5 {
                    f.examples.push(ctx());
                }
            }
        }
    }

    fn skip(&mut self, why: &'static str, ctx: Value) {
        self.skipped += 1;
        *self.skipped_reasons.entry(why).or_default() += 1;
        if self.skipped_examples.len() < 20 {
            let mut c = ctx;
            c["reason"] = json!(why);
            self.skipped_examples.push(c);
        }
    }

    pub fn to_json(&self) -> Value {
        let mut unspecific_total = 0;
        let fields: serde_json::Map<String, Value> = self
            .fields
            .iter()
            .map(|(k, f)| {
                let fog: u64 = f.explained.values().sum();
                let unspecific: u64 = f.unspecific.values().sum();
                unspecific_total += unspecific;
                (k.clone(), json!({"checked": f.checked, "matched": f.matched,
                                   "explained_by_fog": fog, "fog_causes": f.explained, "fog_witnesses": f.witnesses,
                                   "fog_without_concrete_cause": unspecific, "unspecific_causes": f.unspecific,
                                   "unspecific_examples": f.unspecific_examples,
                                   "unexplained": f.unexplained, "examples": f.examples}))
            })
            .collect();
        json!({"pairs": self.pairs, "skipped": self.skipped, "skipped_reasons": self.skipped_reasons,
               "skipped_examples": self.skipped_examples,
               "fog_without_concrete_cause": unspecific_total,
               "api_move": {"checked": self.api.checked, "matched": self.api.matched, "examples": self.api.examples},
               "note": "predictions use world_hypothetical (never-seen cells as floor); enemies assumed to wait; \
                        explained_by_fog needs a concrete unseen cell or object (fog_witnesses), broad blind spots \
                        without one are counted in fog_without_concrete_cause",
               "fields": fields})
    }

    /// Compare one transition. `before` and `after` must be consecutive turns
    /// of one round (`replay` checks and records why it skips others).
    pub fn compare(&mut self, before: &Arena, mem: &Memory, cmd: &Command, after: &Arena, p: &Params) {
        if after.turn_no != before.turn_no + 1 || after.round_id != before.round_id {
            self.skip("not_consecutive", json!({"turn": before.turn_no, "next": after.turn_no}));
            return;
        }
        self.pairs += 1;
        let (pred, _) = predict(before, mem, cmd, p);
        // the counterfactual: the same turn with what the next frame revealed
        let rev = reveal(before, mem, cmd, after, p);
        let (pred2, _) = predict_with(&rev.before, &rev.mem, cmd, &rev.enemy_cmds, p);
        let cmd_of = |id: &str| cmd.mice.iter().find(|c| c.id == id);
        for m in &before.mice {
            let c = cmd_of(&m.id);
            let pm = pred.mice.iter().find(|x| x.id == m.id);
            let am = after.mice.iter().find(|x| x.id == m.id);
            let case = Case {
                m,
                path: walked_path(Some(cmd), &m.id).iter().map(|q| (q[0], q[1])).collect(),
                before,
                after,
                mem,
                rev: &rev,
                pm2: pred2.mice.iter().find(|x| x.id == m.id),
                am,
                ar: after.moves.iter().find(|r| r.mouse_id == m.id),
                p,
                moved_by: None,
            };
            let mut case = case;
            if let (Some(pm), Some(am)) = (pm, am) {
                if pm.position != am.position {
                    let fixed = case.pm2.is_some_and(|x| x.position == am.position);
                    if let Verdict::Concrete(kind, w) = case.judge("position", fixed) {
                        case.moved_by = Some((kind, w));
                    }
                }
            }
            let case = case;
            let ctx = |field: &str, e: Value, a: Value| {
                json!({"round_id": before.round_id, "turn": before.turn_no, "mouse": m.id, "field": field,
                       "expected": e, "actual": a, "command": c})
            };
            let alive2 = case.pm2.is_some() == am.is_some();
            self.note("alive", pm.is_some() == am.is_some(), || case.judge("alive", alive2), || ctx("alive", json!(pm.is_some()), json!(am.is_some())));
            let (Some(pm), Some(am)) = (pm, am) else { continue };
            macro_rules! cmpf {
                ($name:expr, $f:ident) => {
                    let (e, a) = (serde_json::to_value(&pm.$f).unwrap(), serde_json::to_value(&am.$f).unwrap());
                    let fixed = case.pm2.is_some_and(|x| serde_json::to_value(&x.$f).unwrap() == a);
                    self.note($name, e == a, || case.judge($name, fixed), || ctx($name, e.clone(), a.clone()));
                };
            }
            cmpf!("position", position);
            cmpf!("facing", facing);
            cmpf!("hp", hp);
            cmpf!("pocket", pocket);
            cmpf!("equipment", equipment);
            cmpf!("speed", speed);
            cmpf!("dashCooldown", dash_cooldown);
            cmpf!("immunityTurns", immunity_turns);
        }
        for r in &after.moves {
            let Some(pr) = pred.moves.iter().find(|x| x.mouse_id == r.mouse_id) else {
                self.note("moves.present", false, || Verdict::Unexplained, || json!({"turn": before.turn_no, "mouse": r.mouse_id, "actual": r}));
                continue;
            };
            let pr2 = pred2.moves.iter().find(|x| x.mouse_id == r.mouse_id);
            let Some(m) = before.mice.iter().find(|m| m.id == r.mouse_id) else { continue };
            let case = Case {
                m,
                path: walked_path(Some(cmd), &m.id).iter().map(|q| (q[0], q[1])).collect(),
                before,
                after,
                mem,
                rev: &rev,
                pm2: pred2.mice.iter().find(|x| x.id == m.id),
                am: after.mice.iter().find(|x| x.id == m.id),
                ar: Some(r),
                p,
                moved_by: None,
            };
            let v = |x: &MoveResult| -> [Value; 5] {
                [json!(x.action), json!(x.steps), json!(x.reason), json!(x.requested), json!(x.completed)]
            };
            let (e, a) = (v(pr), v(r));
            let e2 = pr2.map(v);
            for (k, name) in ["moves.action", "moves.steps", "moves.reason", "moves.requested", "moves.completed"].into_iter().enumerate() {
                let fixed = e2.as_ref().is_some_and(|e2| e2[k] == a[k]);
                self.note(name, e[k] == a[k], || case.judge(name, fixed), || json!({"turn": before.turn_no, "mouse": r.mouse_id, "field": name,
                                                                                     "expected": e[k], "actual": a[k], "command": cmd_of(&r.mouse_id)}));
            }
        }
    }

    /// Check our `POST /api/move` validation against the server's reply.
    pub fn compare_reply(&mut self, before: &Arena, mem: &Memory, body: &Command, reply: &PublicError, p: &Params) {
        let w = world_from(before, mem, p);
        let ours = w.validate_command(0, body);
        self.api.checked += 1;
        if ours == *reply {
            self.api.matched += 1;
        } else if self.api.examples.len() < 5 {
            self.api.examples.push(json!({"turn": before.turn_no, "body": body, "server": reply, "ours": ours}));
        }
    }
}

/// One frame read from a journal.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub arena: Arena,
    /// the command the server took for this turn (if any)
    pub command: Option<Command>,
    /// the body as sent and the server's reply (raw journals)
    pub sent: Option<(Command, PublicError)>,
    /// a command was sent but its fate is not known (timeout, no reply)
    pub unconfirmed: bool,
}

impl Frame {
    pub fn new(arena: Arena, command: Option<Command>) -> Frame {
        Frame { arena, command, ..Default::default() }
    }
}

/// Frames and the lines that held an arena the reader could not parse.
#[derive(Default)]
pub struct Journal {
    pub frames: Vec<Frame>,
    pub unparsed: Vec<String>,
}

/// Read frames from the bot journal (`event: "turn"` with `observation`,
/// `action`, `submission`), a plain JSONL of `{"arena", "command"}` rows, or a
/// raw request log (`{"method", "path", "status", "request", "response"}`
/// per HTTP request, as `tools/escape_record.py` and the harness write it).
pub fn read_frames(text: &str) -> Vec<Frame> {
    read_journal(text).frames
}

pub fn read_journal(text: &str) -> Journal {
    let mut j = Journal::default();
    let parse_cmd = |x: &Value| -> Option<Command> {
        match x {
            Value::String(s) => serde_json::from_str(s).ok(),
            x if x.is_object() => serde_json::from_value(x.clone()).ok(),
            _ => None,
        }
    };
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let Ok(v): Result<Value, _> = serde_json::from_str(line) else {
            j.unparsed.push(format!("line {}: not JSON", n + 1));
            continue;
        };
        // raw request log
        if let Some(method) = v.get("method").and_then(Value::as_str) {
            let path = v["path"].as_str().unwrap_or("");
            let ok = v["status"].as_u64() == Some(200);
            if method == "GET" && path.starts_with("/api/arena") {
                let Some(body) = v["response"].as_str().filter(|_| ok) else { continue }; // a failed request holds no frame
                match serde_json::from_str::<Value>(body).map_err(|e| e.to_string()).and_then(|b| Arena::parse(&b)) {
                    Ok(arena) => j.frames.push(Frame::new(arena, None)),
                    Err(e) => j.unparsed.push(format!("line {}: {e}", n + 1)),
                }
            } else if method == "POST" && path.starts_with("/api/move") {
                let Some(f) = j.frames.last_mut() else { continue };
                let body = parse_cmd(&v["request"]);
                let reply = v["response"].as_str().and_then(|r| serde_json::from_str::<PublicError>(r).ok());
                match (ok, body, reply) {
                    (true, Some(body), Some(reply)) => {
                        if reply.errors.is_empty() {
                            f.command = Some(body.clone());
                            f.unconfirmed = false;
                        }
                        f.sent = Some((body, reply));
                    }
                    _ if f.command.is_none() => f.unconfirmed = true,
                    _ => {}
                }
            }
            continue;
        }
        let event = v.get("event").and_then(Value::as_str);
        let (arena, command, unconfirmed) = if matches!(event, Some("turn" | "round_finished")) {
            let submission = v["submission"].as_str().unwrap_or("");
            let cmd = if submission == "accepted" { parse_cmd(&v["action"]) } else { None };
            (v.get("observation").cloned(), cmd, submission == "unconfirmed")
        } else {
            (v.get("arena").cloned(), v.get("command").and_then(|c| serde_json::from_value(c.clone()).ok()), false)
        };
        let Some(arena) = arena.filter(|a| !a.is_null()) else { continue };
        match Arena::parse(&arena) {
            Ok(arena) => j.frames.push(Frame { arena, command, sent: None, unconfirmed }),
            Err(e) => j.unparsed.push(format!("line {}: {e}", n + 1)),
        }
    }
    j
}

pub fn replay(frames: &[Frame], p: &Params) -> Report {
    replay_journal(&Journal { frames: frames.to_vec(), unparsed: vec![] }, p)
}

pub fn replay_journal(j: &Journal, p: &Params) -> Report {
    let mut rep = Report::default();
    for e in &j.unparsed {
        rep.skip("unparsed_frame", json!({"error": e}));
    }
    let frames = &j.frames;
    let mut mem = Memory::default();
    // last absorbed frame of the current round, for learning from moves
    let mut last: Option<usize> = None;
    for i in 0..frames.len() {
        let cur = &frames[i].arena;
        if !mem.absorb(cur) {
            rep.skip("late_frame", json!({"round_id": cur.round_id, "turn": cur.turn_no}));
            continue;
        }
        if let Some(k) = last {
            let prev = &frames[k];
            mem.learn_transition(&prev.arena, prev.command.as_ref(), cur);
        }
        last = Some(i);
        if let Some((body, reply)) = &frames[i].sent {
            rep.compare_reply(cur, &mem, body, reply, p);
        }
        if frames[i].unconfirmed {
            rep.skip("command_unconfirmed", json!({"turn": cur.turn_no}));
            continue;
        }
        let Some(cmd) = &frames[i].command else { continue };
        // the next frame of the same round (a repeat of this turn and late
        // frames of finished rounds in between are passed over)
        let next = frames[i + 1..].iter().find(|f| f.arena.round_id != cur.round_id && !mem.finished_rounds.contains(&f.arena.round_id)
            || f.arena.round_id == cur.round_id && f.arena.turn_no > cur.turn_no);
        match next {
            None => rep.skip("no_next_frame", json!({"turn": cur.turn_no})),
            Some(n) if n.arena.round_id != cur.round_id => rep.skip("round_ended", json!({"turn": cur.turn_no})),
            Some(n) if n.arena.turn_no != cur.turn_no + 1 => {
                rep.skip("next_turn_missing", json!({"turn": cur.turn_no, "next_seen": n.arena.turn_no}))
            }
            // memory as it was before the transition
            Some(n) => rep.compare(cur, &mem, cmd, &n.arena, p),
        }
    }
    rep
}
