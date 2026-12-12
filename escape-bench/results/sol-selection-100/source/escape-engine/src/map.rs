//! Round maze: exit in the centre, start zones on the rim, two ring corridors
//! (near the outer border and at about half the radius). Layout details are an
//! original approximation; only the features named in the rules are kept.
use crate::model::*;
use crate::params::Params;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
pub struct Grid {
    pub w: i32,
    pub h: i32,
    pub tiles: Vec<Tile>,
    pub center: Pos,
    pub radius: i32,
    pub outer_ring: i32,
    pub mid_ring: i32,
    /// cells of each spawn zone
    pub spawns: Vec<Vec<Pos>>,
}

impl Grid {
    pub fn idx(&self, p: Pos) -> Option<usize> {
        if p.0 < 0 || p.1 < 0 || p.0 >= self.w || p.1 >= self.h {
            None
        } else {
            Some((p.1 * self.w + p.0) as usize)
        }
    }
    pub fn tile(&self, p: Pos) -> Tile {
        self.idx(p).map(|i| self.tiles[i]).unwrap_or(Tile::Outside)
    }
    pub fn set(&mut self, p: Pos, t: Tile) {
        if let Some(i) = self.idx(p) {
            self.tiles[i] = t;
        }
    }
    pub fn walkable(&self, p: Pos) -> bool {
        self.tile(p).walkable()
    }
    pub fn opaque(&self, p: Pos) -> bool {
        !self.walkable(p)
    }
    pub fn dist_c(&self, p: Pos) -> f64 {
        let dx = (p.0 - self.center.0) as f64;
        let dy = (p.1 - self.center.1) as f64;
        (dx * dx + dy * dy).sqrt()
    }
    /// on the outer ring corridor (for the "running in circles" achievement)
    pub fn on_outer_ring(&self, p: Pos) -> bool {
        (self.dist_c(p) - self.outer_ring as f64).abs() < 0.75 && self.walkable(p)
    }
    pub fn floor_cells(&self) -> Vec<Pos> {
        let mut v = Vec::new();
        for y in 0..self.h {
            for x in 0..self.w {
                if self.tiles[(y * self.w + x) as usize] == Tile::Floor {
                    v.push((x, y));
                }
            }
        }
        v
    }
    /// BFS distances over walkable cells from the given sources (u32::MAX = unreachable)
    pub fn bfs(&self, sources: &[Pos]) -> Vec<u32> {
        let mut d = vec![u32::MAX; self.tiles.len()];
        let mut q = VecDeque::new();
        for &s in sources {
            if let Some(i) = self.idx(s) {
                d[i] = 0;
                q.push_back(s);
            }
        }
        while let Some(p) = q.pop_front() {
            let dp = d[self.idx(p).unwrap()];
            for dir in Dir::ALL {
                let n = dir.step(p);
                if let Some(i) = self.idx(n) {
                    if d[i] == u32::MAX && self.tiles[i].walkable() {
                        d[i] = dp + 1;
                        q.push_back(n);
                    }
                }
            }
        }
        d
    }
}

pub struct World0 {
    pub grid: Grid,
    pub coins: Vec<(Pos, u32)>,
    pub cheese: Vec<(Pos, u32)>,
    pub items: Vec<(Pos, Item)>,
    pub traps: Vec<StaticTrap>,
    pub balls: Vec<Ball>,
}

pub fn generate(p: &Params, rng: &mut Rng) -> World0 {
    let r = p.map_radius.max(20);
    let w = 2 * r + 3;
    let c = (r + 1, r + 1);
    let mut g = Grid {
        w,
        h: w,
        tiles: vec![Tile::Outside; (w * w) as usize],
        center: c,
        radius: r,
        outer_ring: r - 9,
        mid_ring: r / 2,
        spawns: Vec::new(),
    };
    for y in 0..w {
        for x in 0..w {
            if g.dist_c((x, y)) <= r as f64 + 0.5 {
                g.set((x, y), Tile::Wall);
            }
        }
    }
    // maze on the odd lattice (relative to centre so the centre is a lattice cell)
    let lattice = |q: Pos| ((q.0 - c.0) % 2 == 0) && ((q.1 - c.1) % 2 == 0);
    let inside = |g: &Grid, q: Pos| g.dist_c(q) <= (r - 2) as f64;
    let mut visited = vec![false; g.tiles.len()];
    let mut stack = vec![c];
    visited[g.idx(c).unwrap()] = true;
    g.set(c, Tile::Floor);
    while let Some(&cur) = stack.last() {
        let mut opts = Vec::new();
        for d in Dir::ALL {
            let (dx, dy) = d.delta();
            let n = (cur.0 + 2 * dx, cur.1 + 2 * dy);
            if inside(&g, n) && lattice(n) && !visited[g.idx(n).unwrap()] {
                opts.push((n, (cur.0 + dx, cur.1 + dy)));
            }
        }
        if opts.is_empty() {
            stack.pop();
            continue;
        }
        let (n, between) = opts[rng.below(opts.len())];
        visited[g.idx(n).unwrap()] = true;
        g.set(between, Tile::Floor);
        g.set(n, Tile::Floor);
        stack.push(n);
    }
    // braid: knock out some walls between two floor cells to create loops
    for y in 1..w - 1 {
        for x in 1..w - 1 {
            if g.tile((x, y)) != Tile::Wall || !inside(&g, (x, y)) {
                continue;
            }
            let h = g.walkable((x - 1, y)) && g.walkable((x + 1, y)) && !g.walkable((x, y - 1)) && !g.walkable((x, y + 1));
            let v = g.walkable((x, y - 1)) && g.walkable((x, y + 1)) && !g.walkable((x - 1, y)) && !g.walkable((x + 1, y));
            if (h || v) && rng.f64() < p.braid {
                g.set((x, y), Tile::Floor);
            }
        }
    }
    // ring corridors
    for ring in [g.outer_ring, g.mid_ring] {
        for y in 0..w {
            for x in 0..w {
                if (g.dist_c((x, y)) - ring as f64).abs() < 0.75 {
                    g.set((x, y), Tile::Floor);
                }
            }
        }
    }
    // exit: small plaza with the teleport in the middle
    for dy in -1..=1 {
        for dx in -1..=1 {
            g.set((c.0 + dx, c.1 + dy), Tile::Floor);
        }
    }
    g.set(c, Tile::Exit);
    // spawn zones: 4x4 blocks on the rim, a corridor inward to the outer ring
    let k = p.spawn_zones.max(1);
    for z in 0..k {
        let a = 2.0 * std::f64::consts::PI * (z as f64 + 0.5) / k as f64;
        let (ux, uy) = (a.cos(), a.sin());
        let _ = (ux, uy);
        let sc = (c.0 + (ux * (r - 3) as f64).round() as i32, c.1 + (uy * (r - 3) as f64).round() as i32);
        let mut cells = Vec::new();
        for dy in -2..2 {
            for dx in -2..2 {
                let q = (sc.0 + dx, sc.1 + dy);
                if g.tile(q) != Tile::Outside {
                    g.set(q, Tile::Spawn(z as u16));
                    cells.push(q);
                }
            }
        }
        // wall the block in, then cut one corridor toward the centre
        for dy in -3..3 {
            for dx in -3..3 {
                let q = (sc.0 + dx, sc.1 + dy);
                if !g.tile(q).is_spawn() && g.tile(q) != Tile::Outside {
                    g.set(q, Tile::Wall);
                }
            }
        }
        // 4-connected corridor from the zone cell nearest the centre to the outer ring
        let mut cur = *cells.iter().min_by(|a, b| g.dist_c(**a).partial_cmp(&g.dist_c(**b)).unwrap()).unwrap();
        for _ in 0..(2 * r) {
            let (dx, dy) = (c.0 - cur.0, c.1 - cur.1);
            cur = if dx.abs() >= dy.abs() { (cur.0 + dx.signum(), cur.1) } else { (cur.0, cur.1 + dy.signum()) };
            if g.tile(cur).is_spawn() {
                continue;
            }
            let was_floor = g.tile(cur) == Tile::Floor;
            g.set(cur, Tile::Floor);
            if was_floor && g.dist_c(cur) <= g.outer_ring as f64 + 0.8 {
                break;
            }
        }
        g.spawns.push(cells);
    }

    // drop floor islands cut off by the spawn walls
    let reach = g.bfs(&[c]);
    for i in 0..g.tiles.len() {
        if reach[i] == u32::MAX && g.tiles[i] == Tile::Floor {
            g.tiles[i] = Tile::Wall;
        }
    }

    // placement
    let all_spawn: Vec<Pos> = g.spawns.iter().flatten().copied().collect();
    let from_spawn = g.bfs(&all_spawn);
    let mut floor = g.floor_cells();
    rng.shuffle(&mut floor);
    let mut used = std::collections::HashSet::new();
    let take = |pred: &dyn Fn(Pos) -> bool, used: &mut std::collections::HashSet<Pos>, rng: &mut Rng| -> Option<Pos> {
        for _ in 0..200 {
            let q = floor[rng.below(floor.len())];
            if !used.contains(&q) && pred(q) {
                used.insert(q);
                return Some(q);
            }
        }
        None
    };
    let mut coins = Vec::new();
    for _ in 0..p.coin_piles {
        if let Some(q) = take(&|_| true, &mut used, rng) {
            // richer toward the centre
            let closeness = 1.0 - g.dist_c(q) / r as f64;
            let amount = 1 + rng.below(2) as u32 + (closeness * 3.0) as u32;
            coins.push((q, amount));
        }
    }
    let mut cheese = Vec::new();
    for _ in 0..p.cheese_piles {
        if let Some(q) = take(&|_| true, &mut used, rng) {
            cheese.push((q, 1));
        }
    }
    let mut items = Vec::new();
    for it in Item::ALL {
        for _ in 0..p.items_each {
            if let Some(q) = take(&|_| true, &mut used, rng) {
                items.push((q, it));
            }
        }
    }
    let gi = |q: Pos| g.idx(q).unwrap();
    let safe = |q: Pos| from_spawn[gi(q)] > p.trap_safe_steps && from_spawn[gi(q)] != u32::MAX;
    let mut traps = Vec::new();
    for (kind, n) in [(TrapKind::Hatch, p.hatches), (TrapKind::Teleport, p.teleports)] {
        for _ in 0..n {
            if let Some(q) = take(&|q| safe(q), &mut used, rng) {
                traps.push(StaticTrap { kind, pos: q, active_from: 0 });
            }
        }
    }
    let mut balls = Vec::new();
    for _ in 0..p.balls {
        let straight = |q: Pos| {
            Dir::ALL.iter().any(|d| {
                let mut s = q;
                (0..4).all(|_| {
                    s = d.step(s);
                    g.walkable(s)
                })
            })
        };
        if let Some(q) = take(&|q| safe(q) && straight(q), &mut used, rng) {
            let dirs: Vec<Dir> = Dir::ALL.iter().copied().filter(|d| g.walkable(d.step(q))).collect();
            balls.push(Ball { pos: q, dir: dirs[rng.below(dirs.len())], active_from: 0 });
        }
    }
    World0 { grid: g, coins, cheese, items, traps, balls }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maze_connected_and_has_features() {
        let p = Params::default();
        let w = generate(&p, &mut Rng::new(7));
        let g = &w.grid;
        assert_eq!(g.tile(g.center), Tile::Exit);
        assert_eq!(g.spawns.len(), p.spawn_zones);
        let d = g.bfs(&[g.center]);
        for zone in &g.spawns {
            assert!(zone.iter().any(|&q| d[g.idx(q).unwrap()] != u32::MAX), "spawn not connected");
        }
        let unreachable = g.floor_cells().iter().filter(|&&q| d[g.idx(q).unwrap()] == u32::MAX).count();
        assert_eq!(unreachable, 0);
        assert!(!w.traps.is_empty() && !w.balls.is_empty());
    }
}
