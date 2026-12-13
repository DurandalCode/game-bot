//! Evacuation on a shared, partially observed map. The planner uses no World data.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    engine::TeamCmd,
    model::Dir,
};
use std::collections::HashMap;
mod balls;
pub use balls::BallRule;
mod dispatch;
mod harvest;
mod reserve;
mod scout;
mod shield;
mod spacing;
pub use dispatch::Dispatch;
mod guide;
mod safety;
pub(crate) use guide::Escort;
pub use guide::GuideStats;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Standard,
    Scout,
    Carrier,
    Rim,
    Atlas,
    Trail(Trail),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trail {
    Rescue,
    Raid,
    Forage,
    Supply24,
    Medic,
    Shelter,
    Trace,
    Relay,
    Salvage,
}

impl Route {
    fn shelter(self) -> bool {
        matches!(
            self,
            Self::Trail(Trail::Shelter | Trail::Relay | Trail::Salvage)
        )
    }

    fn trace(self) -> bool {
        matches!(
            self,
            Self::Trail(Trail::Trace | Trail::Relay | Trail::Salvage)
        )
    }
}

const UNKNOWN: u8 = 0;
const PASSAGE: u8 = 1;
const WALL: u8 = 2;
const DOOR: u8 = 3;
const COIN: u8 = 1;
const CHEESE: u8 = 2;
const BAG: u8 = 4;
const BOOTS: u8 = 8;
const CAP: u8 = 16;
const BELT: u8 = 32;

// The outer border of the array is a sentinel wall.
#[derive(Clone, Copy, Default)]
struct Cell {
    terrain: u8,
    loot: u8,
    crossed: bool,
    busy: bool,
    hatch: u32,
    lane: u32,
    // Scratch data scoped to one BFS.
    depth: u16,
    prev: u32,
    risk: u16,
}

#[derive(Default)]
pub struct Courier2 {
    round: String,
    side: P2,
    stride: usize,
    cells: Vec<Cell>,
    queue: Vec<usize>,
    orders: HashMap<String, Vec<P2>>,
    prior_hp: HashMap<String, i32>,
    avoid_loops: bool,
    spacing: bool,
    held: std::collections::HashSet<String>,
    inspected: HashMap<(String, P2), u32>,
    last: Option<u32>,
    doors: Vec<usize>,
    supply_remaining: u32,
    search_until: HashMap<String, u32>,
    forecast: Vec<P2>,
    guide: guide::Guidance,
    balls: balls::BallMemory,
    dispatch: Option<Dispatch>,
    runner: Option<String>,
    paid: bool,
    loads: HashMap<String, u32>,
    spills: HashMap<P2, (u32, u32)>,
}

impl Courier2 {
    // Dense storage avoids per-mouse hash tables. About 13 MiB at 823x823.
    fn init(&mut self, a: &Arena, size: P2) {
        let w = size[0] as usize + 2;
        let h = size[1] as usize + 2;
        *self = Self {
            round: a.round_id.clone(),
            supply_remaining: self.supply_remaining,
            guide: guide::Guidance::with_mode(self.guide.mode),
            dispatch: self.dispatch,
            avoid_loops: self.avoid_loops,
            spacing: self.spacing,
            paid: self.paid,
            balls: balls::BallMemory::with_rule(self.balls.rule),
            side: size,
            stride: w,
            cells: vec![Cell::default(); w * h],
            ..Self::default()
        };
        for y in 0..h {
            self.cells[y * w].terrain = WALL;
            self.cells[y * w + w - 1].terrain = WALL;
        }
        for x in 0..w {
            self.cells[x].terrain = WALL;
            self.cells[(h - 1) * w + x].terrain = WALL;
        }
    }

    fn idx(&self, p: P2) -> usize {
        (p[1] as usize + 1) * self.stride + p[0] as usize + 1
    }
    fn pos(&self, i: usize) -> P2 {
        [(i % self.stride) as i32 - 1, (i / self.stride) as i32 - 1]
    }
    fn inside(&self, p: P2) -> bool {
        p[0] >= 0 && p[1] >= 0 && p[0] < self.side[0] && p[1] < self.side[1]
    }
    fn center(&self) -> P2 {
        self.side.map(|v| v / 2)
    }
    fn radius(&self, p: P2) -> i32 {
        let [x, y] = self.center();
        (((x - p[0]).pow(2) + (y - p[1]).pow(2)) as f64)
            .sqrt()
            .round() as i32
    }
    fn mark(&mut self, p: P2, terrain: u8) {
        if !self.inside(p) {
            return;
        }
        let i = self.idx(p);
        if self.cells[i].terrain == DOOR {
            return;
        }
        let fresh = self.cells[i].terrain == UNKNOWN;
        self.cells[i].terrain = terrain;
        self.cells[i].loot = 0;
        // The server has single-tile openings in otherwise solid corners.
        // Observe each corner tile independently, keep normal room prediction.
        let corner = matches!(self.dispatch, Some(Dispatch::Beacon | Dispatch::Rescue))
            && (0..2).all(|axis| (p[axis] - self.center()[axis]).rem_euclid(4) >= 2);
        if fresh && !corner {
            let r = self.radius(p);
            let half = self.side[0] / 2;
            if r > 5 && r < half - 24 && (r - (half - 18) / 2).abs() > 5 {
                // In the maze proper, observations tend to cover 2x2 blocks.
                // Direct observations always override a guess.
                let [x, y] = self.center();
                let x = p[0] - (p[0] - x).rem_euclid(2);
                let y = p[1] - (p[1] - y).rem_euclid(2);
                for q in [[x, y], [x + 1, y], [x, y + 1], [x + 1, y + 1]] {
                    if self.inside(q) {
                        let j = self.idx(q);
                        if self.cells[j].terrain == UNKNOWN {
                            self.cells[j].terrain = terrain;
                        }
                    }
                }
            }
        }
    }
    fn loot(&mut self, p: P2, flag: u8) {
        if self.inside(p) {
            let i = self.idx(p);
            self.cells[i].loot |= flag;
        }
    }
    fn observe(&mut self, a: &Arena) {
        if a.mice.is_empty() {
            for i in self.doors.drain(..) {
                self.cells[i].terrain = PASSAGE;
            }
        }
        if self.last.and_then(|t| t.checked_add(1)) == Some(a.turn_no) {
            for r in &a.moves {
                let Some(path) = self.orders.remove(&r.mouse_id) else {
                    continue;
                };
                if r.action != "move" || r.requested as usize != path.len() {
                    continue;
                }
                let n = r.steps as usize;
                if matches!(self.dispatch, Some(Dispatch::Beacon | Dispatch::Rescue))
                    && r.reason == "trap"
                    && n > 0
                    && path.get(n - 1) == Some(&r.position)
                    && a.trap_events.iter().all(|e| e.mouse_id != r.mouse_id)
                {
                    // A 50 HP loss without relocation is consistent with a hatch.
                    // Ambiguous fatal collisions only close the lane temporarily.
                    let hatch = a.mice.iter().find(|m| m.id == r.mouse_id).is_some_and(|m| {
                        self.prior_hp.get(&m.id).is_some_and(|&hp| hp - m.hp == 50)
                    });
                    let i = self.idx(r.position);
                    if hatch {
                        self.cells[i].hatch = a.turn_no.saturating_add(4);
                    } else if !r.alive {
                        self.cells[i].lane = a.turn_no.saturating_add(1);
                    }
                }
                for (j, &q) in path.iter().take(n).enumerate() {
                    let i = self.idx(q);
                    self.cells[i].terrain = PASSAGE;
                    if j + 1 < n || r.completed {
                        self.cells[i].crossed = true;
                    }
                }
                if let Some(&next) = path.get(n) {
                    let i = self.idx(next);
                    match r.reason.as_str() {
                        "spawn" => {
                            self.cells[i].terrain = DOOR;
                            self.doors.push(i);
                        }
                        "border" | "wall" => self.mark(next, WALL),
                        _ => {}
                    }
                }
            }
        }
        self.last = Some(a.turn_no);
        self.orders.clear();
        for &p in &a.cells {
            self.mark(p, PASSAGE);
        }
        for &p in &a.walls {
            self.mark(p, WALL);
        }
        for m in &a.mice {
            self.mark(m.position, PASSAGE);
        }
        for p in &a.coins {
            self.loot(p.position, COIN);
        }
        for p in &a.cheese {
            self.loot(p.position, CHEESE);
        }
        if self.avoid_loops || self.dispatch == Some(Dispatch::Rescue) {
            // Bags can retain duplicate equipment after pickup. Suppress only
            // this collector, and forget the mark if the bag disappears.
            if self.avoid_loops {
                // A new casualty may have replenished the bag. Mouse IDs
                // can also be reused once an expedition ends.
                self.inspected.retain(|(id, q), _| {
                    a.mice.iter().any(|m| m.id == *id)
                        && !a.moves.iter().any(|r| !r.alive && r.position == *q)
                });
            }
            self.inspected.retain(|(_, q), until| {
                *until > a.turn_no
                    && (!a.cells.contains(q) || a.bags.iter().any(|b| b.position == *q))
            });
            for m in &a.mice {
                if a.bags.iter().any(|b| b.position == m.position) {
                    self.inspected
                        .insert((m.id.clone(), m.position), a.turn_no.saturating_add(45));
                }
            }
        }
        for p in &a.bags {
            self.loot(p.position, BAG);
        }
        for &p in &a.caps {
            self.loot(p, CAP);
        }
        for &p in &a.boots {
            self.loot(p, BOOTS);
        }
        for &p in &a.belts {
            self.loot(p, BELT);
        }
        for e in &a.trap_events {
            if e.kind == "hatch" && self.inside(e.position) {
                let i = self.idx(e.position);
                // Event observed on N+1. In the test model the hatch
                // is usable up to N+4, and becomes dangerous on N+5.
                self.cells[i].hatch = a.turn_no.saturating_add(4);
            }
        }
        for b in a.traps.iter().filter(|b| b.kind == "ball" && b.active) {
            if !self.inside(b.position) {
                continue;
            }
            let Some(mut dir) = Dir::parse(&b.facing) else {
                continue;
            };
            let mut p = b.position;
            for _ in 0..=6 {
                let i = self.idx(p);
                self.cells[i].lane = a.turn_no.saturating_add(1);
                let next = |d: Dir| {
                    let (dx, dy) = d.delta();
                    let q = [p[0] + dx, p[1] + dy];
                    (self.inside(q) && self.cells[self.idx(q)].terrain < WALL).then_some(q)
                };
                if next(dir).is_none() {
                    dir = dir.opposite();
                }
                let Some(q) = next(dir) else { break };
                p = q;
            }
        }
    }
    fn value(&self, f: u8, m: &MouseDto) -> i32 {
        let carrying = m.pocket.coins;
        let cap = 7 + 2 * u32::from(m.equipment.belt > 0);
        if f & CAP != 0 && m.equipment.cap == 0 {
            return 135;
        }
        if f & BOOTS != 0 && m.equipment.boots == 0 {
            return 110;
        }
        if f & CHEESE != 0 && m.pocket.cheese < 2 {
            return if m.hp <= 75 {
                190
            } else if m.pocket.cheese == 0 {
                105
            } else {
                65
            };
        }
        if f & COIN != 0 && carrying < cap {
            return if carrying == 0 { 65 } else { 38 };
        }
        if f & BAG != 0 && (carrying < cap || m.pocket.cheese < 2) {
            return 36;
        }
        if f & BELT != 0 && m.equipment.belt == 0 {
            return 22;
        }
        0
    }

    // The usual Atlas route wins until we know a way out. After that,
    // a nearby pile may justify a short side trip. The BFS tree gives a
    // concrete return via the fork, even when Manhattan distance is misleading.
    fn supply_stop(&self, m: &MouseDto, mut exit: usize) -> Option<usize> {
        let room = (7 + 2 * u32::from(m.equipment.belt > 0)).saturating_sub(m.pocket.coins);
        let speed = m.speed.max(1);
        let direct = u32::from(self.cells[exit].depth - 1).div_ceil(speed);
        let slack = self.supply_remaining.saturating_sub(direct + 2);
        if room == 0 || slack == 0 || (m.pocket.coins > 0 && m.hp <= 50) {
            return None;
        }
        let max_side: u32 = match m.pocket.coins {
            0 => 20,
            1..=4 => 10,
            _ => 4,
        };
        let max_side = if self.dispatch.is_some_and(Dispatch::basket)
            && self.radius(m.position) <= self.center()[0] / 2
        {
            match m.pocket.coins {
                0..=3 => 32,
                4..=6 => 16,
                _ => 4,
            }
        } else if self.dispatch.is_some_and(Dispatch::rich) {
            max_side * 2
        } else {
            max_side
        };
        let mut trunk = vec![exit];
        while self.cells[exit].depth > 1 {
            exit = self.cells[exit].prev as usize;
            trunk.push(exit);
        }
        trunk.reverse();
        let mut best = None;
        for &i in &self.queue {
            let item = self.cells[i];
            if item.depth <= 1 || item.busy || item.terrain != PASSAGE {
                continue;
            }
            // Bag contents are opaque. Do not retry a bag already crossed
            // by the team or risk an existing load for an uncertain pickup.
            let coin = item.loot & COIN != 0;
            if !coin && (item.loot & BAG == 0 || item.crossed || m.pocket.coins != 0) {
                continue;
            }
            let mut fork = i;
            let mut side = 0;
            while side <= max_side && trunk.get(self.cells[fork].depth as usize - 1) != Some(&fork)
            {
                fork = self.cells[fork].prev as usize;
                side += 1;
            }
            // The route through the exit would evacuate before the pickup.
            if side > max_side || Some(&fork) == trunk.last() || 2 * side.div_ceil(speed) > slack {
                continue;
            }
            let risk = u32::from(item.risk - self.cells[fork].risk);
            let cost = 2 * side + risk * 2 + u32::from(item.depth) / 4 + 16 * u32::from(!coin);
            if cost <= 4 * max_side {
                let key = (cost, item.depth, i);
                best = Some(best.map_or(key, |v| key.min(v)));
            }
        }
        best.map(|(_, _, i)| i)
    }

    fn route(&mut self, m: &MouseDto, now: u32, role: Route) -> Vec<P2> {
        let start = self.idx(m.position);
        let center = self.idx(self.center());
        let origin = self.radius(m.position);
        let w = self.stride;
        let mut suppressed = Vec::new();
        if self.avoid_loops || self.dispatch == Some(Dispatch::Rescue) {
            for (id, pos) in self.inspected.keys() {
                if id == &m.id {
                    let i = self.idx(*pos);
                    if self.cells[i].loot & BAG != 0 {
                        self.cells[i].loot &= !BAG;
                        suppressed.push(i);
                    }
                }
            }
        }
        let mut best = None;
        self.cells[start].depth = 1;
        self.cells[start].risk = 0;
        self.queue.push(start);
        let mut head = 0;
        // Depth and node limits also bound the cost of a disconnected maze.
        let mut limit = 500;
        let clinic = self.dispatch.is_some_and(Dispatch::clinic);
        let mut treatment = None;
        while head < self.queue.len() {
            let i = self.queue[head];
            head += 1;
            let c = self.cells[i];
            let d = i32::from(c.depth) - 1;
            if d > limit || head > 7000 {
                break;
            }
            if i != start && !c.busy {
                if clinic && c.loot != 0 {
                    if let Some(cost) = self.treatment(m, i, d as u32) {
                        let key = (cost, d, i);
                        treatment = Some(treatment.map_or(key, |v| key.min(v)));
                    }
                }
                let pickup = if c.loot == 0 {
                    0
                } else {
                    self.value(c.loot, m)
                };
                // Commit only small detours to a visible or remembered coin.
                // Keep the health/gear priority for an injured runner.
                let pickup = if self.balls.freight()
                    && c.loot & COIN != 0
                    && m.pocket.coins < 5
                    && (m.hp > 50 || m.pocket.coins == 0)
                {
                    pickup.max(if m.pocket.coins == 0 { 145 } else { 95 })
                } else {
                    pickup
                };
                let pickup = if c.loot == 0 {
                    0
                } else {
                    self.dispatch_value(m, i, pickup)
                };
                let pickup = match role {
                    Route::Trail(Trail::Salvage) if c.loot & BAG != 0 && m.pocket.coins < 7 => {
                        pickup
                            + self
                                .spills
                                .get(&self.pos(i))
                                .map_or(0, |&(coins, _)| 55 * coins.min(7 - m.pocket.coins) as i32)
                    }
                    Route::Trail(Trail::Medic) if c.loot & CHEESE != 0 && m.pocket.cheese < 2 => {
                        if m.hp <= 75 {
                            460
                        } else if m.pocket.cheese == 0 {
                            260
                        } else {
                            120
                        }
                    }
                    Route::Trail(Trail::Medic) if c.loot & CAP != 0 && m.equipment.cap == 0 => 350,
                    Route::Trail(
                        Trail::Supply24
                        | Trail::Medic
                        | Trail::Trace
                        | Trail::Shelter
                        | Trail::Relay
                        | Trail::Salvage,
                    ) => pickup,
                    Route::Trail(Trail::Forage) => {
                        let cash = if c.loot & (BAG | COIN) != 0 && m.pocket.coins < 7 {
                            195
                        } else {
                            pickup
                        };
                        if c.loot & CHEESE != 0 && m.pocket.cheese < 2 {
                            cash.max(if m.hp <= 75 { 380 } else { 280 })
                        } else {
                            cash
                        }
                    }
                    Route::Trail(_) if c.loot & (BAG | COIN) != 0 && m.pocket.coins < 7 => {
                        pickup * 3
                    }
                    _ => pickup,
                };
                let goal = if role == Route::Rim {
                    self.radius(self.pos(i)) >= self.center()[0] - 21
                } else {
                    i == center
                };
                if goal || c.terrain == UNKNOWN || (pickup > 0 && role != Route::Rim) {
                    let gain = origin - self.radius(self.pos(i));
                    let risk = c.risk as i32;
                    let caution = if self.dispatch == Some(Dispatch::Lane)
                        && m.pocket.coins > 0
                        && m.equipment.cap == 0
                    {
                        if m.hp <= 75 {
                            6
                        } else {
                            4
                        }
                    } else {
                        2
                    };
                    // Progress toward the exit competes with length and the number
                    // of cells no teammate has yet traversed successfully.
                    let score = match role {
                        Route::Rim => -6 * gain - d - 3 * risk,
                        Route::Atlas
                        | Route::Trail(
                            Trail::Supply24
                            | Trail::Medic
                            | Trail::Trace
                            | Trail::Shelter
                            | Trail::Relay
                            | Trail::Salvage,
                        ) => 9 * gain - d - caution * risk + pickup,
                        Route::Trail(Trail::Raid) => 8 * gain - d - 2 * risk + pickup,
                        Route::Trail(_) => 10 * gain - d - 3 * risk + pickup,

                        Route::Standard => 6 * gain - d - 3 * risk + pickup,
                        Route::Scout => 7 * gain - d - 2 * risk + pickup,
                        // Prefer tested corridors and pick up the first load.
                        Route::Carrier => {
                            6 * gain - d - 5 * risk
                                + pickup
                                + if c.loot & COIN != 0 && m.pocket.coins == 0 {
                                    55
                                } else {
                                    0
                                }
                        }
                    };
                    let candidate = (goal, score, -risk, i);
                    best = Some(best.map_or(candidate, |v| candidate.max(v)));
                    // Look beyond the nearest frontier to reuse shared routes.
                    let horizon = match role {
                        Route::Atlas
                        | Route::Trail(
                            Trail::Supply24
                            | Trail::Medic
                            | Trail::Trace
                            | Trail::Shelter
                            | Trail::Relay
                            | Trail::Salvage,
                        ) => 140,
                        Route::Trail(_) => 240,
                        _ => 72,
                    };
                    limit = limit.min(d + horizon);
                }
            }
            // Probe at most one unknown cell before the next observation.
            if c.terrain == UNKNOWN {
                continue;
            }
            // Depth d is the number of steps before entering neighbour j.
            // Near rechecks future corridors on the next observation. It
            // still avoids stopping on a trap about to fire under the mouse.
            let arrival = if !matches!(self.guide.mode, None | Some(Escort::Near)) {
                now.saturating_add(d as u32 / m.speed.max(1))
            } else {
                now
            };
            for j in [i - w, i + 1, i + w, i - 1] {
                if self.balls.rule == Some(BallRule::Reflect)
                    && (d as u32) < m.speed
                    && self.balls.incoming(self.pos(j))
                {
                    continue;
                }
                let n = &mut self.cells[j];
                if n.terrain >= WALL
                    || (n.hatch != 0 && n.hatch <= arrival)
                    || self.balls.lane_blocked(n.lane, now, d as u32, m.speed)
                {
                    continue;
                }
                let risk = c.risk + u16::from(!n.crossed);
                if n.depth == 0 {
                    self.queue.push(j);
                    n.depth = c.depth + 1;
                } else if n.depth != c.depth + 1 || risk >= n.risk {
                    continue;
                }
                n.prev = i as u32;
                n.risk = risk;
            }
        }
        let mut path = vec![];
        if let Some((goal, _, _, mut i)) = best {
            if let Some((_, _, stop)) = treatment.filter(|_| !goal) {
                i = stop;
            }
            if goal
                && self.runner.as_ref() != Some(&m.id)
                && (role == Route::Trail(Trail::Supply24) || self.balls.freight())
            {
                i = self.supply_stop(m, i).unwrap_or(i);
                if i == center
                    && self
                        .dispatch
                        .is_some_and(|p| p == Dispatch::Prospect || p.topup())
                {
                    i = self.prospect(m, now, center).unwrap_or(center);
                }
            }
            while i != start {
                path.push(self.pos(i));
                i = self.cells[i].prev as usize;
            }
            path.reverse();
            if role.trace()
                && (m.pocket.coins > 0 || self.dispatch.is_some_and(Dispatch::column))
                && m.equipment.cap == 0
            {
                self.detour(start, &mut path);
                if self.dispatch == Some(Dispatch::Shield) {
                    self.shield(m, now, &mut path);
                }
            }
            if self.dispatch == Some(Dispatch::Harvest) {
                self.harvest(m, now, &mut path);
            }
            if self.guide.uses_scouts() && m.pocket.coins > 0 && m.equipment.cap == 0 {
                self.guide
                    .routes
                    .insert(m.id.clone(), path.iter().take(16).copied().collect());
            }
            path.truncate(m.speed as usize);
            if matches!(role, Route::Atlas | Route::Trail(_)) {
                if let Some(k) = path.iter().position(|&q| {
                    let c = self.cells[self.idx(q)];
                    !c.busy
                        && c.loot != 0
                        && self.dispatch_value(m, self.idx(q), self.value(c.loot, m)) > 0
                }) {
                    path.truncate(k + 1);
                }
            }
            if role == Route::Carrier && m.pocket.coins == 0 {
                if let Some(k) = path.iter().position(|&q| {
                    let c = self.cells[self.idx(q)];
                    !c.busy && c.loot & COIN != 0
                }) {
                    path.truncate(k + 1);
                }
            }
            self.balls.limit(m, &mut path);
            if m.hp <= 75
                && m.equipment.cap == 0
                && (self.dispatch == Some(Dispatch::Haven)
                    || (self.dispatch == Some(Dispatch::Cove) && m.pocket.coins > 0))
            {
                self.sheltered_stop(m, now, &mut path);
            }
            let shelter = role.shelter() && m.equipment.cap == 0;
            while path.last().is_some_and(|&p| {
                self.cells[self.idx(p)].busy
                    || (shelter && self.forecast.contains(&p))
                    || self.balls.unsafe_end(m, p)
                    || (self.guide.mode.is_some() && self.expires(p, now))
            }) {
                path.pop();
            }
        }
        for i in suppressed {
            self.cells[i].loot |= BAG;
        }
        for i in self.queue.drain(..) {
            self.cells[i].depth = 0;
        }
        path
    }

    pub fn decide(&mut self, a: &Arena, size: P2) -> TeamCmd {
        self.plan(a, size, &[], |_| Some(Route::Standard))
    }

    /// Observe the full frame even when only some mice go into the maze.
    pub(crate) fn plan(
        &mut self,
        a: &Arena,
        size: P2,
        reserved: &[P2],
        role_of: impl Fn(&MouseDto) -> Option<Route>,
    ) -> TeamCmd {
        let mut cmd = TeamCmd::default();
        if size.iter().any(|&v| !(3..=2048).contains(&v))
            || a.mice
                .iter()
                .any(|m| (0..2).any(|k| m.position[k] < 0 || m.position[k] >= size[k]))
        {
            return cmd;
        }
        if self.round != a.round_id || self.side != size {
            self.init(a, size);
        }
        if self.guide.mode.is_some() {
            self.read_probes(a);
        }
        self.observe(a);
        if matches!(self.dispatch, Some(Dispatch::Beacon | Dispatch::Rescue)) {
            self.prior_hp.clear();
            self.prior_hp
                .extend(a.mice.iter().map(|m| (m.id.clone(), m.hp)));
        }
        // The server reuses the IDs of fallen mice in subsequent expeditions.
        self.search_until
            .retain(|id, _| a.mice.iter().any(|m| &m.id == id));
        if self.dispatch == Some(Dispatch::Scout) {
            self.scout_tracks(a);
        }
        self.track_balls(a);
        self.select_runner(a);
        self.forecast.clear();
        let mut forecasted = false;
        // Reserve stationary endpoints, not entire paths. Teammates
        // are allowed to follow the same tested corridor in a column.
        let mut busy = Vec::new();
        for q in a
            .mice
            .iter()
            .chain(&a.enemy)
            .map(|m| m.position)
            .chain(reserved.iter().copied())
        {
            if self.inside(q) {
                let i = self.idx(q);
                self.cells[i].busy = true;
                busy.push(i);
            }
        }
        for m in &a.mice {
            let Some(role) = role_of(m) else { continue };
            if !forecasted && role.shelter() {
                self.forecast = self.forecast(a);
                forecasted = true;
            }
            let start = self.idx(m.position);
            self.cells[start].busy = false;
            let mut order = MouseCmd {
                id: m.id.clone(),
                ..Default::default()
            };
            if m.hp <= 75
                && m.pocket.cheese > 0
                && !(self.guide.mode.is_some() && self.expires(m.position, a.turn_no))
                && (self.balls.cure()
                    || self.dispatch.is_some_and(Dispatch::clinic)
                    || role.shelter()
                    || self.cells[start].lane != a.turn_no.saturating_add(1))
            {
                order.heal = Some(
                    if (self.balls.cure() || self.dispatch.is_some_and(Dispatch::clinic))
                        && m.hp <= 25
                        && m.pocket.cheese >= 2
                    {
                        2
                    } else {
                        1
                    },
                );
            } else {
                let path = self.route(m, a.turn_no, role);
                if let Some(&end) = path.last() {
                    let i = self.idx(end);
                    self.cells[i].busy = true;
                    busy.push(i);
                    self.orders.insert(m.id.clone(), path.clone());
                    order.path = Some(path);
                }
            }
            if order.path.is_none() {
                self.cells[start].busy = true;
            }
            if order.path.is_some() || order.heal.is_some() {
                cmd.mice.push(order);
            }
        }
        if self.guide.uses_scouts() {
            self.escort(a, &mut cmd);
        }
        if self.spacing {
            self.separate(a, &mut cmd);
        }
        for i in busy {
            self.cells[i].busy = false;
        }
        cmd
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MoveResult, Pile, TrapEventDto};

    pub(super) fn frame() -> Arena {
        Arena {
            round_id: "r1".into(),
            turn_no: 10,
            mice: vec![MouseDto {
                id: "c".into(),
                position: [1, 5],
                facing: "right".into(),
                hp: 100,
                speed: 5,
                ..Default::default()
            }],
            cells: (1..=5).map(|x| [x, 5]).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn first_runner_skips_the_detour_until_a_confirmed_delivery() {
        let mut a = frame();
        a.cells.push([3, 4]);
        a.coins.push(Pile::at(3, 4));
        for (coins, paid, end) in [(3, false, [3, 4]), (4, false, [5, 5]), (4, true, [3, 4])] {
            a.mice[0].pocket.coins = coins;
            let mut bot = cartographer::Cartographer::dispatch(Dispatch::First);
            bot.set_paid(paid);
            let cmd = bot.decide(&a, [11; 2], 30);
            assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&end));
        }
    }

    #[test]
    fn supply_only_tops_up_with_slack_and_healthy_cargo() {
        let mut a = frame();
        a.cells.push([3, 4]);
        a.coins.push(Pile::at(3, 4));
        for (load, hp, left, end) in [
            (0, 100, 30, [3, 4]),
            (3, 100, 30, [3, 4]),
            (3, 50, 30, [5, 5]),
            (7, 100, 30, [5, 5]),
            (0, 100, 2, [5, 5]),
        ] {
            a.mice[0].pocket.coins = load;
            a.mice[0].hp = hp;
            for mut bot in [
                cartographer::Cartographer::trail(Trail::Supply24),
                cartographer::Cartographer::ball_rule(BallRule::Freight),
                cartographer::Cartographer::ball_rule(BallRule::Ferry),
                cartographer::Cartographer::dispatch(Dispatch::Freight25),
                cartographer::Cartographer::dispatch(Dispatch::Rich),
                cartographer::Cartographer::dispatch(Dispatch::Stock),
            ] {
                let cmd = bot.decide(&a, [11; 2], left);
                assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&end));
            }
        }
    }

    #[test]
    fn supply_does_not_chase_loot_beyond_exit_or_reserved_by_a_teammate() {
        let mut a = frame();
        a.cells.extend([[6, 5], [3, 4]]);
        a.coins.extend([Pile::at(6, 5), Pile::at(3, 4)]);
        let mut bot = Courier2 {
            supply_remaining: 60,
            ..Default::default()
        };
        let cmd = bot.plan(&a, [11; 2], &[[3, 4]], |_| {
            Some(Route::Trail(Trail::Supply24))
        });
        assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&[5, 5]));
    }

    #[test]
    fn prioritizes_exit_with_cargo() {
        let mut a = frame();
        let mut bot = Courier2::default();
        a.coins.push(Pile::at(3, 5));
        a.mice[0].pocket.coins = 5;
        let order = bot.decide(&a, [11; 2]);
        assert_eq!(
            order.mice[0].path.as_deref(),
            Some([[2, 5], [3, 5], [4, 5], [5, 5]].as_slice())
        );
        a.turn_no += 1;
        a.mice[0].position = [3, 5];
        a.mice[0].pocket.coins = 7;
        a.coins.clear();
        let order = bot.decide(&a, [11; 2]);
        assert_eq!(
            order.mice[0].path.as_deref(),
            Some([[4, 5], [5, 5]].as_slice())
        );
    }

    #[test]
    fn probe_updates_the_right_cell_only_on_consecutive_frames() {
        for skip in [1, 2] {
            let mut a = frame();
            let mut bot = Courier2::default();
            bot.init(&a, [11; 2]);
            bot.observe(&a);
            bot.orders.insert("c".into(), vec![[2, 5], [3, 5], [4, 5]]);
            a.turn_no += skip;
            a.cells.clear();
            a.moves.push(MoveResult {
                mouse_id: "c".into(),
                action: "move".into(),
                requested: 3,
                steps: 1,
                reason: "wall".into(),
                ..Default::default()
            });
            bot.observe(&a);
            let cell = bot.cells[bot.idx([3, 5])];
            assert_eq!(cell.terrain == WALL, skip == 1);
            assert!(!bot.cells[bot.idx([4, 5])].crossed);
        }
    }

    #[test]
    fn direct_sight_overrides_inference_and_round_changes_clear_memory() {
        let mut a = frame();
        let mut bot = Courier2::default();
        bot.init(&a, [823; 2]);
        bot.mark([315, 315], WALL);
        let guess = bot.idx([316, 315]);
        assert_eq!(bot.cells[guess].terrain, WALL);
        bot.mark([316, 315], PASSAGE);
        assert_eq!(bot.cells[guess].terrain, PASSAGE);
        a.round_id = "r2".into();
        bot.decide(&a, [823; 2]);
        assert_eq!(bot.cells[guess].terrain, UNKNOWN);
    }

    #[test]
    fn rearmed_hatch_is_not_used_as_a_shortcut() {
        let mut a = frame();
        a.trap_events.push(TrapEventDto {
            kind: "hatch".into(),
            position: [2, 5],
            ..Default::default()
        });
        let mut bot = Courier2::default();
        let cmd = bot.decide(&a, [11; 2]);
        assert!(cmd.mice[0].path.as_ref().unwrap().contains(&[2, 5]));
        a.turn_no += 4;
        a.trap_events.clear();
        let cmd = bot.decide(&a, [11; 2]);
        assert!(cmd
            .mice
            .iter()
            .all(|m| !m.path.as_deref().unwrap_or_default().contains(&[2, 5])));
    }
}

#[path = "cartographer.rs"]
pub mod cartographer;
