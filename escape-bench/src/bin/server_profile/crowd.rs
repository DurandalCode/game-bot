//! The rim crowd: opponents for the test-server profile.
//!
//! What the test server showed (calibration rounds, see
//! results/server-calibration/report.md): about a hundred squads of 5 share
//! the map; visible enemies sit almost only near the rim (1.3 % of visible
//! cells at radius >= 380, 0.55 % at 350–380, under 0.1 % deeper); they hit
//! our mice outside the start rooms about 3 times per 100 mouse-turns; few
//! carry coins. Their strategies are unknown. This crowd reproduces those
//! measurable traits, not any team's logic: it leaves the room, roams a band
//! `depth` steps deep from the start rooms, takes coins it passes, and dashes
//! visible enemies from the side or back with probability `aggression`.
//! It is judge-side code (reads World), so it must never be ranked.
use escape_bench::{
    api::MouseCmd,
    engine::{TeamCmd, World},
    model::{Dir, Pos, Rng, Tile},
};
use std::collections::{HashMap, HashSet, VecDeque};

pub struct Crowd {
    pub aggression: f64,
    /// band of `depth` BFS steps from the start rooms
    band: Vec<Pos>,
    in_band: Vec<bool>,
    traps: HashSet<Pos>,
    routes: HashMap<String, (Vec<Pos>, u32)>,
    rng: Rng,
}

fn bfs(
    w: &World,
    traps: &HashSet<Pos>,
    start: Pos,
    max: usize,
    mut stop: impl FnMut(Pos) -> bool,
) -> Option<Vec<Pos>> {
    let mut parent: HashMap<Pos, Pos> = HashMap::from([(start, start)]);
    let mut q = VecDeque::from([(start, 0usize)]);
    while let Some((p, d)) = q.pop_front() {
        if p != start && stop(p) {
            let mut path = vec![p];
            let mut cur = p;
            while parent[&cur] != start {
                cur = parent[&cur];
                path.push(cur);
            }
            path.reverse();
            return Some(path);
        }
        if d >= max {
            continue;
        }
        for dir in Dir::ALL {
            let n = dir.step(p);
            let t = w.grid.tile(n);
            if parent.contains_key(&n)
                || !t.walkable()
                || traps.contains(&n)
                || (t.is_spawn() && !w.grid.tile(p).is_spawn())
            {
                continue;
            }
            parent.insert(n, p);
            q.push_back((n, d + 1));
        }
    }
    None
}

impl Crowd {
    pub fn new(w: &World, depth: u32, aggression: f64, seed: u64) -> Crowd {
        let rooms: Vec<Pos> = w.grid.spawns.iter().flatten().copied().collect();
        let d = w.grid.bfs(&rooms);
        let mut band = Vec::new();
        let mut in_band = vec![false; w.grid.tiles.len()];
        for (i, &v) in d.iter().enumerate() {
            if v != u32::MAX && v > 0 && v <= depth && w.grid.tiles[i] == Tile::Floor {
                let p = ((i as i32) % w.grid.w, (i as i32) / w.grid.w);
                band.push(p);
                in_band[i] = true;
            }
        }
        Crowd {
            aggression,
            band,
            in_band,
            traps: w.traps.iter().map(|t| t.pos).collect(),
            routes: HashMap::new(),
            rng: Rng::new(seed),
        }
    }

    fn banded(&self, w: &World, p: Pos) -> bool {
        w.grid.idx(p).is_some_and(|i| self.in_band[i])
    }

    /// Orders for every crowd team (`teams`), written into `cmds`.
    pub fn decide(&mut self, w: &World, teams: &[usize], cmds: &mut [Option<TeamCmd>]) {
        let mut at: HashMap<Pos, Vec<usize>> = HashMap::new();
        for (i, m) in w.mice.iter().enumerate() {
            if m.alive {
                at.entry(m.pos).or_default().push(i);
            }
        }
        let range = w.p.dash_range as i32;
        for &t in teams {
            let mut cmd = TeamCmd::default();
            let mut ends: HashSet<Pos> = HashSet::new();
            for m in w.on_map(t).collect::<Vec<_>>() {
                let me = &w.mice[m];
                if let Some(order) = self.attack(w, m, &at, range) {
                    cmd.mice.push(order);
                    continue;
                }
                let speed = w.speed(me);
                let route = self.route(w, m);
                let mut path: Vec<Pos> = route.into_iter().take(speed).collect();
                while path.last().is_some_and(|e| ends.contains(e)) {
                    path.pop();
                }
                if let Some(&end) = path.last() {
                    ends.insert(end);
                    cmd.mice.push(MouseCmd {
                        id: me.id.clone(),
                        path: Some(path.iter().map(|q| [q.0, q.1]).collect()),
                        ..Default::default()
                    });
                } else {
                    ends.insert(me.pos);
                }
            }
            cmds[t] = Some(cmd);
        }
    }

    /// A dash at a visible enemy that it would hit from the side or back.
    fn attack(
        &mut self,
        w: &World,
        m: usize,
        at: &HashMap<Pos, Vec<usize>>,
        range: i32,
    ) -> Option<MouseCmd> {
        let me = &w.mice[m];
        if w.turn < me.dash_ready_at
            || w.grid.tile(me.pos).is_spawn()
            || self.rng.f64() >= self.aggression
        {
            return None;
        }
        let (fx, fy) = me.facing.delta();
        let mut best: Option<(i32, Vec<Pos>, String)> = None;
        for dy in -range - 1..=range + 1 {
            for dx in -range - 1..=range + 1 {
                let cell = (me.pos.0 + dx, me.pos.1 + dy);
                let Some(list) = at.get(&cell) else { continue };
                for &e in list {
                    let target = &w.mice[e];
                    if target.team == me.team
                        || target.immunity > 0
                        || w.grid.tile(cell).is_spawn()
                        || !w.sees(m, cell)
                    {
                        continue;
                    }
                    if target.facing == me.facing.opposite() {
                        continue; // a front hit: 20 HP, not worth the cooldown
                    }
                    let stop = (cell.0 - fx, cell.1 - fy);
                    let path = if stop == me.pos {
                        Some(vec![])
                    } else {
                        bfs(w, &self.traps, me.pos, range as usize, |p| p == stop)
                    };
                    let Some(mut path) = path else { continue };
                    path.push(cell);
                    let value = target.coins as i32 * 10 - path.len() as i32;
                    if best.as_ref().is_none_or(|b| value > b.0) {
                        best = Some((value, path, target.id.clone()));
                    }
                }
            }
        }
        let (_, path, target) = best?;
        Some(MouseCmd {
            id: me.id.clone(),
            path: Some(path.iter().map(|q| [q.0, q.1]).collect()),
            target: Some(target),
            ..Default::default()
        })
    }

    /// The rest of the mouse's current route, replanned when it is off it,
    /// stale or done: out of the room, to a nearby coin, or to a random cell
    /// of the band.
    fn route(&mut self, w: &World, m: usize) -> Vec<Pos> {
        let me = &w.mice[m];
        if let Some((path, since)) = self.routes.get_mut(&me.id) {
            if let Some(k) = path.iter().position(|&q| q == me.pos) {
                path.drain(..=k);
            }
            if !path.is_empty()
                && w.turn.saturating_sub(*since) < 40
                && w.grid.walkable(path[0])
                && path[0] != me.pos
            {
                let next = path[0];
                if (next.0 - me.pos.0).abs() + (next.1 - me.pos.1).abs() == 1 {
                    return path.clone();
                }
            }
        }
        let fresh = if w.grid.tile(me.pos).is_spawn() {
            bfs(w, &self.traps, me.pos, 12, |p| !w.grid.tile(p).is_spawn())
        } else if let Some(path) = bfs(w, &self.traps, me.pos, 8, |p| w.coins.contains_key(&p)) {
            Some(path)
        } else {
            let mut found = None;
            for _ in 0..8 {
                let goal = self.band[self.rng.below(self.band.len())];
                if (goal.0 - me.pos.0).abs() + (goal.1 - me.pos.1).abs() > 40 {
                    continue;
                }
                found = bfs(w, &self.traps, me.pos, 60, |p| p == goal);
                if found.is_some() {
                    break;
                }
            }
            // no band cell near: head back into the band
            found.or_else(|| bfs(w, &self.traps, me.pos, 60, |p| self.banded(w, p)))
        };
        let path = fresh.unwrap_or_default();
        self.routes.insert(me.id.clone(), (path.clone(), w.turn));
        path
    }
}
