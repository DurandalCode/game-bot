//! Shadow: rebuild a World from one team's /api/arena (plus memory of the
//! map seen so far), apply the accepted command with the engine, and compare
//! the predicted squad with the next /api/arena, mouse by mouse.
//!
//! Enemies are assumed to wait (their commands are unknown). Map memory keeps
//! one of Unknown / Wall / Passage per cell with the turn it was seen; a newer
//! frame overrides, a late frame never does, a new roundId resets. Planning
//! uses `world_from` (never-seen cells are Unknown and not walkable). Replay
//! may use `world_hypothetical` (never-seen cells as floor); such predictions
//! are tagged as fog, not as confirmed. Hidden traps are known only after a
//! trapEvent; bag contents are never known.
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
    /// hidden traps revealed by trapEvents: pos -> (kind, fired at turn)
    pub traps: HashMap<Pos, (TrapKind, u32)>,
    pub exit: Option<Pos>,
    pub spawn_cells: HashSet<Pos>,
    /// first turn each own mouse id was seen (for spawn-delay damage)
    pub first_seen: HashMap<String, u32>,
    /// own mice seen with immunity > 0 at least once: they have left the spawn
    /// (the extent of a start zone is not in the API)
    pub left_spawn: HashSet<String>,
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
        let new_squad = a.mice.iter().all(|m| !self.first_seen.contains_key(&m.id)) && !a.mice.is_empty();
        for m in &a.mice {
            self.first_seen.entry(m.id.clone()).or_insert(a.turn_no);
            if m.immunity_turns > 0 {
                self.left_spawn.insert(m.id.clone());
            }
            self.max = (self.max.0.max(m.position[0]), self.max.1.max(m.position[1]));
        }
        if new_squad {
            // a fresh squad stands in a start zone
            for m in &a.mice {
                self.spawn_cells.insert((m.position[0], m.position[1]));
            }
        }
        for e in &a.trap_events {
            let kind = match e.kind.as_str() {
                "hatch" => TrapKind::Hatch,
                "teleport" => TrapKind::Teleport,
                _ => continue,
            };
            // the event reports last turn's trigger; keep the latest one
            let fired = a.turn_no.saturating_sub(1);
            let e = self.traps.entry((e.position[0], e.position[1])).or_insert((kind, fired));
            if fired >= e.1 {
                *e = (kind, fired);
            }
        }
        true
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
    let w = mem.max.0.max(1) + 30;
    let h = mem.max.1.max(1) + 30;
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
    let push = |world: &mut World, d: &MouseDto, team: usize| {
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
            left_spawn: !in_spawn || d.immunity_turns > 0,
            spawned_at: *mem.first_seen.get(&d.id).unwrap_or(&a.turn_no),
            alive: true,
            trail: vec![pos],
            distance: 0,
            ring_run: 0,
        });
    };
    for d in &a.mice {
        // an own mouse never seen with immunity has not left its start zone yet:
        // its cell is part of the zone even if the squad did not spawn on it
        if !mem.left_spawn.contains(&d.id) && d.immunity_turns == 0 {
            world.grid.set((d.position[0], d.position[1]), Tile::Spawn(0));
        }
        push(&mut world, d, 0);
    }
    for d in &a.enemy {
        let tid = d.team_id.clone().unwrap_or_else(|| "enemy".into());
        let t = *team_of.entry(tid.clone()).or_insert_with(|| world.add_team(&tid, &tid));
        push(&mut world, d, t);
    }
    // vision: only what dash validity needs (who sees which enemy)
    world.vis = vec![Vec::new(); world.mice.len()];
    let own_n = a.mice.len();
    for (k, e) in a.enemy.iter().enumerate() {
        for viewer in e.seen_by.iter().flatten() {
            if let Some(i) = a.mice.iter().position(|m| &m.id == viewer) {
                world.vis[i].push((e.position[0], e.position[1]));
            }
        }
        let _ = own_n + k;
    }
    for c in &a.coins {
        world.coins.insert((c[0], c[1]), c[2] as u32);
    }
    for c in &a.cheese {
        world.cheese.insert((c[0], c[1]), c[2] as u32);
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
    let mut w = world_hypothetical(a, mem, p);
    let mut cmds = vec![None; w.teams.len()];
    cmds[0] = Some(TeamCmd { recall: cmd.recall, mice: cmd.mice.clone() });
    w.step(&cmds);
    let mut out = Arena { round_id: a.round_id.clone(), turn_no: w.turn, ..Default::default() };
    for m in w.mice.iter().filter(|m| m.alive && m.team == 0) {
        out.mice.push(crate::obs::mouse_dto(&w, m, false, vec![]));
    }
    out.moves = w.teams[0].last_moves.clone();
    out.trap_events = w.teams[0].last_trap_events.clone();
    (out, w)
}

#[derive(Default, Debug)]
pub struct FieldScore {
    pub checked: u64,
    pub matched: u64,
    /// mismatches with at least one known blind spot of the shadow, by cause
    pub explained: BTreeMap<&'static str, u64>,
    pub examples: Vec<Value>,
}

#[derive(Default, Debug)]
pub struct Report {
    pub pairs: u64,
    pub skipped: u64,
    pub fields: BTreeMap<String, FieldScore>,
}

/// Blind spots of the shadow. A mismatch with one of these is not counted as
/// a rules error; each is reported separately so none hides the others.
fn causes(
    m: &MouseDto,
    c: Option<&MouseCmd>,
    before: &Arena,
    after: &Arena,
    mem: &Memory,
    pm: Option<&MouseDto>,
    am: Option<&MouseDto>,
) -> Vec<&'static str> {
    let mut out = Vec::new();
    let path: Vec<P2> = c.and_then(|c| c.path.clone()).unwrap_or_default();
    let end = path.last().copied().unwrap_or(m.position);
    let in_view = |q: &P2| before.cells.contains(q);
    if after.trap_events.iter().any(|e| e.mouse_id == m.id) {
        out.push("trap_event");
    }
    if path.iter().any(|q| mem.seen((q[0], q[1])).is_none()) {
        out.push("path_through_unknown");
    }
    if before.enemy.iter().any(|e| manhattan((e.position[0], e.position[1]), (m.position[0], m.position[1])) <= 13) {
        out.push("enemy_in_view");
    }
    if !mem.left_spawn.contains(&m.id) {
        out.push("spawn_extent_unknown");
    }
    if before.bags.iter().any(|b| b.position == end || path.contains(&b.position)) {
        out.push("hidden_bag");
    }
    if !in_view(&end) && !path.is_empty() {
        out.push("loot_out_of_view");
    }
    if !before.traps.is_empty() {
        out.push("ball_in_view");
    }
    // the server cut the path for a contest the shadow could not see
    if after.moves.iter().any(|r| r.mouse_id == m.id && r.reason == "collision") {
        out.push("collision_with_unseen");
    }
    // hp lost or death with no trap event and no enemy in view: a hit from a
    // mouse the team could not see (cannot be told apart from a rules error
    // without the server's log, so it is its own bucket)
    let died = am.is_none() && after.moves.iter().any(|r| r.mouse_id == m.id && r.reason == "dead");
    let hurt = match (pm, am) {
        // armor absorbs a whole hit: hp stays, the armor goes
        (Some(p), Some(a)) => a.hp < p.hp || a.equipment.armor < p.equipment.armor,
        _ => died,
    };
    if hurt && out.is_empty() {
        out.push("unseen_attacker");
    }
    // left the map quietly while the exit was not yet learned
    let quiet_exit = am.is_none() && pm.is_some() && !died
        && !after.moves.iter().any(|r| r.mouse_id == m.id && matches!(r.reason.as_str(), "recalled" | "trap" | "teleport"));
    if quiet_exit && mem.exit != Some((end[0], end[1])) {
        out.push("exit_unknown");
    }
    out
}

impl Report {
    fn note(&mut self, field: &str, ok: bool, why: &[&'static str], ctx: impl FnOnce() -> Value) {
        let f = self.fields.entry(field.into()).or_default();
        f.checked += 1;
        if ok {
            f.matched += 1;
        } else if let Some(&first) = why.first() {
            *f.explained.entry(first).or_default() += 1;
        } else if f.examples.len() < 5 {
            f.examples.push(ctx());
        }
    }

    pub fn to_json(&self) -> Value {
        let fields: serde_json::Map<String, Value> = self
            .fields
            .iter()
            .map(|(k, f)| {
                let fog: u64 = f.explained.values().sum();
                let unexplained = f.checked - f.matched - fog;
                (k.clone(), json!({"checked": f.checked, "matched": f.matched, "explained_by_fog": fog,
                                   "fog_causes": f.explained, "unexplained": unexplained, "examples": f.examples}))
            })
            .collect();
        json!({"pairs": self.pairs, "skipped": self.skipped,
               "note": "predictions use world_hypothetical (never-seen cells as floor); enemies assumed to wait",
               "fields": fields})
    }

    /// Compare one transition.
    pub fn compare(&mut self, before: &Arena, mem: &Memory, cmd: &Command, after: &Arena, p: &Params) {
        if after.turn_no != before.turn_no + 1 || after.round_id != before.round_id {
            self.skipped += 1;
            return;
        }
        self.pairs += 1;
        let (pred, _) = predict(before, mem, cmd, p);
        let cmd_of = |id: &str| cmd.mice.iter().find(|c| c.id == id);
        for m in &before.mice {
            let c = cmd_of(&m.id);
            let pm = pred.mice.iter().find(|x| x.id == m.id);
            let am = after.mice.iter().find(|x| x.id == m.id);
            let why = causes(m, c, before, after, mem, pm, am);
            let ctx = |field: &str, e: Value, a: Value| {
                json!({"round_id": before.round_id, "turn": before.turn_no, "mouse": m.id, "field": field,
                       "expected": e, "actual": a, "command": c})
            };
            self.note("alive", pm.is_some() == am.is_some(), &why, || ctx("alive", json!(pm.is_some()), json!(am.is_some())));
            let (Some(pm), Some(am)) = (pm, am) else { continue };
            macro_rules! cmpf {
                ($name:expr, $f:ident) => {
                    let (e, a) = (serde_json::to_value(&pm.$f).unwrap(), serde_json::to_value(&am.$f).unwrap());
                    self.note($name, e == a, &why, || ctx($name, e.clone(), a.clone()));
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
                self.note("moves.present", false, &[], || json!({"turn": before.turn_no, "mouse": r.mouse_id, "actual": r}));
                continue;
            };
            let why = match before.mice.iter().find(|m| m.id == r.mouse_id) {
                Some(m) => causes(m, cmd_of(&r.mouse_id), before, after, mem,
                                  pred.mice.iter().find(|x| x.id == r.mouse_id), after.mice.iter().find(|x| x.id == r.mouse_id)),
                None => vec![],
            };
            for (name, e, a) in [
                ("moves.action", json!(pr.action), json!(r.action)),
                ("moves.steps", json!(pr.steps), json!(r.steps)),
                ("moves.reason", json!(pr.reason), json!(r.reason)),
                ("moves.requested", json!(pr.requested), json!(r.requested)),
                ("moves.completed", json!(pr.completed), json!(r.completed)),
            ] {
                self.note(name, e == a, &why, || json!({"turn": before.turn_no, "mouse": r.mouse_id, "field": name,
                                                        "expected": e, "actual": a, "command": cmd_of(&r.mouse_id)}));
            }
        }
    }
}

/// One accepted transition read from a journal.
pub struct Frame {
    pub arena: Arena,
    pub command: Option<Command>,
}

/// Read frames from either the bot journal (`event: "turn"` with
/// `observation`, `action`, `submission`) or a plain JSONL of
/// `{"arena": {...}, "command": {...}}` rows.
pub fn read_frames(text: &str) -> Vec<Frame> {
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v): Result<Value, _> = serde_json::from_str(line) else { continue };
        let (arena, command) = if v.get("event").and_then(Value::as_str) == Some("turn") || v.get("event").and_then(Value::as_str) == Some("round_finished") {
            let accepted = v["submission"].as_str().map_or(false, |s| s == "accepted");
            let cmd = if accepted {
                match &v["action"] {
                    Value::String(s) => serde_json::from_str(s).ok(),
                    x if x.is_object() => serde_json::from_value(x.clone()).ok(),
                    _ => None,
                }
            } else {
                None
            };
            (v.get("observation").cloned(), cmd)
        } else {
            (v.get("arena").cloned(), v.get("command").and_then(|c| serde_json::from_value(c.clone()).ok()))
        };
        let Some(arena) = arena.and_then(|a| serde_json::from_value::<Arena>(a).ok()) else { continue };
        out.push(Frame { arena, command });
    }
    out
}

pub fn replay(frames: &[Frame], p: &Params) -> Report {
    let mut rep = Report::default();
    let mut mem = Memory::default();
    for i in 0..frames.len() {
        if !mem.absorb(&frames[i].arena) {
            rep.skipped += 1; // late frame of a finished round
            continue;
        }
        if i > 0 {
            let (prev, cur) = (&frames[i - 1].arena, &frames[i].arena);
            if prev.round_id == cur.round_id {
                mem.learn_exit(prev, cur);
            }
        }
        let Some(cmd) = &frames[i].command else { continue };
        // the next frame of the same round; late frames of other rounds in between are skipped
        let round = &frames[i].arena.round_id;
        let Some(next) = frames[i + 1..].iter().find(|f| f.arena.round_id == *round || !mem.finished_rounds.contains(&f.arena.round_id)) else { continue };
        // memory as it was before the transition
        rep.compare(&frames[i].arena, &mem, cmd, &next.arena, p);
    }
    rep
}
