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
    if p.maze_scale > 1 || p.spawn_rooms {
        return generate_scaled(p, rng);
    }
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

    let (coins, cheese, items, traps, balls) = place(p, &g, rng, r, Counts::of(p, 1.0));
    World0 { grid: g, coins, cheese, items, traps, balls }
}

/// How many objects of each kind to place.
pub struct Counts {
    pub coins: usize,
    pub cheese: usize,
    pub items: usize,
    pub hatches: usize,
    pub teleports: usize,
    pub balls: usize,
}

impl Counts {
    /// The counts of `p`, each multiplied by `scale` (rounded).
    pub fn of(p: &Params, scale: f64) -> Counts {
        let n = |v: usize| if scale == 1.0 { v } else { (v as f64 * scale).round() as usize };
        let t = |v: usize| if p.trap_scale == 1.0 { n(v) } else { (n(v) as f64 * p.trap_scale).round() as usize };
        Counts {
            coins: n(p.coin_piles),
            cheese: n(p.cheese_piles),
            items: n(p.items_each),
            hatches: t(p.hatches),
            teleports: t(p.teleports),
            balls: t(p.balls),
        }
    }
}

type Placed = (Vec<(Pos, u32)>, Vec<(Pos, u32)>, Vec<(Pos, Item)>, Vec<StaticTrap>, Vec<Ball>);

/// Resources and traps on random floor cells; traps keep `trap_safe_steps`
/// away from every spawn cell. Same draws as the original local-123 code.
fn place(p: &Params, g: &Grid, rng: &mut Rng, r: i32, n: Counts) -> Placed {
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
    // test-server-v2: thinner resources on the rim band. The extra draw is
    // made only when the keep chance is below 1, so other profiles keep
    // their maps.
    let rim = 0.935 * g.w as f64 / 2.0;
    let on_rim = |q: Pos| {
        let c = (g.w - 1) as f64 / 2.0;
        (((q.0 as f64 - c).powi(2) + (q.1 as f64 - c).powi(2)).sqrt()) >= rim
    };
    let keep = |q: Pos, k: usize, rng: &mut Rng| p.rim_resource_keep[k] >= 1.0 || !on_rim(q) || rng.f64() < p.rim_resource_keep[k];
    let mut coins = Vec::new();
    for _ in 0..n.coins {
        if let Some(q) = take(&|_| true, &mut used, rng) {
            if !keep(q, 0, rng) {
                continue;
            }
            // richer toward the centre
            let closeness = 1.0 - g.dist_c(q) / r as f64;
            let amount = 1 + rng.below(2) as u32 + (closeness * 3.0) as u32;
            coins.push((q, amount));
        }
    }
    let mut cheese = Vec::new();
    for _ in 0..n.cheese {
        if let Some(q) = take(&|_| true, &mut used, rng) {
            if !keep(q, 1, rng) {
                continue;
            }
            cheese.push((q, 1));
        }
    }
    let mut items = Vec::new();
    for it in Item::ALL {
        for _ in 0..n.items {
            if let Some(q) = take(&|_| true, &mut used, rng) {
                if !keep(q, 2, rng) {
                    continue;
                }
                items.push((q, it));
            }
        }
    }
    let gi = |q: Pos| g.idx(q).unwrap();
    let safe = |q: Pos| from_spawn[gi(q)] > p.trap_safe_steps && from_spawn[gi(q)] != u32::MAX;
    let mut traps = Vec::new();
    for (kind, n) in [(TrapKind::Hatch, n.hatches), (TrapKind::Teleport, n.teleports)] {
        for _ in 0..n {
            if let Some(q) = take(&|q| safe(q), &mut used, rng) {
                traps.push(StaticTrap { kind, pos: q, active_from: 0 });
            }
        }
    }
    let mut balls = Vec::new();
    for _ in 0..n.balls {
        let straight = |q: Pos| {
            Dir::ALL.iter().any(|d| {
                let mut s = q;
                (0..4).all(|_| {
                    s = d.step(s);
                    g.walkable(s)
                })
            })
        };
        let deep = |q: Pos| {
            let c = (g.w - 1) as f64 / 2.0;
            !p.rim_ball_free || (((q.0 as f64 - c).powi(2) + (q.1 as f64 - c).powi(2)).sqrt()) < rim - 8.0
        };
        if let Some(q) = take(&|q| safe(q) && straight(q) && deep(q), &mut used, rng) {
            let dirs: Vec<Dir> = Dir::ALL.iter().copied().filter(|d| g.walkable(d.step(q))).collect();
            balls.push(Ball { pos: q, dir: dirs[rng.below(dirs.len())], active_from: 0 });
        }
    }
    (coins, cheese, items, traps, balls)
}

/// test-server layout (CONFIRMED features, see params.rs): the local-123
/// maze carved on a coarse grid and scaled by `maze_scale`, so corridors and
/// walls are 2 cells thick and floor sits on a lattice of step 4 around the
/// centre; an outer ring corridor `2 * ring_half_width` wide; the rim lined
/// with `spawn_room`-wide start rooms, one door each toward the centre.
/// ASSUMPTION (never observed, no mouse got closer than radius ~300): the mid
/// ring at half the outer ring radius and the exit plaza, both scaled.
fn generate_scaled(p: &Params, rng: &mut Rng) -> World0 {
    let k = p.maze_scale.max(1);
    let w = if p.map_size > 0 { p.map_size } else { 2 * p.map_radius + 3 };
    let half = (w - 1) / 2;
    let c = (half, half);
    let r = p.map_radius.min(half - 1);
    let ring = if p.outer_ring > 0 { p.outer_ring } else { r - 9 };
    let mut g = Grid {
        w,
        h: w,
        tiles: vec![Tile::Outside; (w * w) as usize],
        center: c,
        radius: r,
        outer_ring: ring,
        mid_ring: ring / 2,
        spawns: Vec::new(),
    };
    for y in 0..w {
        for x in 0..w {
            if g.dist_c((x, y)) <= r as f64 + 0.5 {
                g.set((x, y), Tile::Wall);
            }
        }
    }
    // coarse maze, the local-123 algorithm, reaching just past the outer ring
    let rc = ring / k + 2;
    let wc = 2 * rc + 3;
    let cc = (rc + 1, rc + 1);
    let coarse = coarse_maze(rc, wc, cc, p.braid, rng);
    let maze_edge = ring as f64 - p.ring_half_width;
    for y in 0..w {
        for x in 0..w {
            if g.dist_c((x, y)) > maze_edge {
                continue;
            }
            let q = (cc.0 + (x - c.0).div_euclid(k), cc.1 + (y - c.1).div_euclid(k));
            if q.0 >= 0 && q.1 >= 0 && q.0 < wc && q.1 < wc && coarse[(q.1 * wc + q.0) as usize] {
                g.set((x, y), Tile::Floor);
            }
        }
    }
    // ring corridors at full resolution
    for radius in [ring, ring / 2] {
        for y in 0..w {
            for x in 0..w {
                if (g.dist_c((x, y)) - radius as f64).abs() <= p.ring_half_width {
                    g.set((x, y), Tile::Floor);
                }
            }
        }
    }
    // exit plaza: the scaled 3×3 coarse plaza, the teleport in the centre
    for dy in -k..2 * k {
        for dx in -k..2 * k {
            g.set((c.0 + dx, c.1 + dy), Tile::Floor);
        }
    }
    g.set(c, Tile::Exit);
    for dy in -p.exit_radius..=p.exit_radius {
        for dx in -p.exit_radius..=p.exit_radius {
            if g.tile((c.0 + dx, c.1 + dy)) == Tile::Floor {
                g.set((c.0 + dx, c.1 + dy), Tile::Exit);
            }
        }
    }
    // start rooms side by side along the rim: `spawn_room` cells across,
    // `spawn_depth` deep along the axis that points most to the centre, walls
    // shared with the neighbours, a corridor from the middle of the inner face
    let width = p.spawn_room.max(1);
    let depth = p.spawn_depth.max(1);
    let ring_r = if p.spawn_ring > 0 { p.spawn_ring } else { r - 6 };
    let slots = ((2.0 * std::f64::consts::PI * ring_r as f64) / (width + 1) as f64).floor() as usize;
    let mut interior = std::collections::HashSet::new();
    let mut walls = std::collections::HashSet::new();
    for i in 0..slots {
        let a = 2.0 * std::f64::consts::PI * (i as f64 + 0.5) / slots as f64;
        let q = (c.0 + (a.cos() * ring_r as f64).round() as i32, c.1 + (a.sin() * ring_r as f64).round() as i32);
        let (ux, uy) = (c.0 - q.0, c.1 - q.1);
        let inward = if ux.abs() >= uy.abs() { (ux.signum(), 0) } else { (0, uy.signum()) };
        // offsets across (t) and along (d, positive toward the centre)
        let cell = |t: i32, d: i32| {
            if inward.0 != 0 { (q.0 + d * inward.0, q.1 + t) } else { (q.0 + t, q.1 + d * inward.1) }
        };
        let (t0, d0) = (-(width - 1) / 2, -(depth - 1) / 2);
        let (t1, d1) = (t0 + width - 1, d0 + depth - 1);
        let room: Vec<Pos> = (d0..=d1).flat_map(|d| (t0..=t1).map(move |t| (t, d))).map(|(t, d)| cell(t, d)).collect();
        let shell: Vec<Pos> = (d0 - 1..=d1 + 1)
            .flat_map(|d| (t0 - 1..=t1 + 1).map(move |t| (t, d)))
            .filter(|&(t, d)| t < t0 || t > t1 || d < d0 || d > d1)
            .map(|(t, d)| cell(t, d))
            .collect();
        let clash = room.iter().any(|x| interior.contains(x) || walls.contains(x)) || shell.iter().any(|x| interior.contains(x));
        if clash || shell.iter().chain(&room).any(|&x| g.tile(x) == Tile::Outside) {
            continue;
        }
        let z = g.spawns.len() as u16;
        let mut zone = room.clone();
        for &x in &room {
            g.set(x, Tile::Spawn(z));
            interior.insert(x);
        }
        for &x in &shell {
            g.set(x, Tile::Wall);
            walls.insert(x);
        }
        // CONFIRMED: a 1-wide corridor leaves the middle of the inner face and
        // runs straight to the ring; it belongs to the start zone (mice stand
        // on it with immunity 0, the immunity shows only past its end)
        let mut cur = cell((t0 + t1) / 2, d1);
        for _ in 0..12 {
            cur = (cur.0 + inward.0, cur.1 + inward.1);
            if g.tile(cur) == Tile::Floor {
                break;
            }
            g.set(cur, Tile::Spawn(z));
            interior.insert(cur);
            zone.push(cur);
        }
        g.spawns.push(zone);
    }
    // drop floor islands
    let reach = g.bfs(&[c]);
    for i in 0..g.tiles.len() {
        if reach[i] == u32::MAX && g.tiles[i] == Tile::Floor {
            g.tiles[i] = Tile::Wall;
        }
    }
    let scale = if p.per_10k_floor { g.floor_cells().len() as f64 / 10_000.0 } else { 1.0 };
    let (coins, cheese, items, traps, balls) = place(p, &g, rng, r, Counts::of(p, scale));
    World0 { grid: g, coins, cheese, items, traps, balls }
}

/// The local-123 maze on its own grid: floor flags, lattice rooms at even
/// offsets from `cc`, braided like local-123.
fn coarse_maze(rc: i32, wc: i32, cc: Pos, braid: f64, rng: &mut Rng) -> Vec<bool> {
    let idx = |q: Pos| (q.1 * wc + q.0) as usize;
    let dist = |q: Pos| (((q.0 - cc.0) as f64).powi(2) + ((q.1 - cc.1) as f64).powi(2)).sqrt();
    let inside = |q: Pos| q.0 > 0 && q.1 > 0 && q.0 < wc - 1 && q.1 < wc - 1 && dist(q) <= (rc - 2) as f64;
    let lattice = |q: Pos| (q.0 - cc.0) % 2 == 0 && (q.1 - cc.1) % 2 == 0;
    let mut floor = vec![false; (wc * wc) as usize];
    let mut visited = vec![false; (wc * wc) as usize];
    let mut stack = vec![cc];
    visited[idx(cc)] = true;
    floor[idx(cc)] = true;
    while let Some(&cur) = stack.last() {
        let mut opts = Vec::new();
        for d in Dir::ALL {
            let (dx, dy) = d.delta();
            let n = (cur.0 + 2 * dx, cur.1 + 2 * dy);
            if inside(n) && lattice(n) && !visited[idx(n)] {
                opts.push((n, (cur.0 + dx, cur.1 + dy)));
            }
        }
        if opts.is_empty() {
            stack.pop();
            continue;
        }
        let (n, between) = opts[rng.below(opts.len())];
        visited[idx(n)] = true;
        floor[idx(between)] = true;
        floor[idx(n)] = true;
        stack.push(n);
    }
    let walkable = |f: &Vec<bool>, q: Pos| q.0 >= 0 && q.1 >= 0 && q.0 < wc && q.1 < wc && f[idx(q)];
    for y in 1..wc - 1 {
        for x in 1..wc - 1 {
            if floor[idx((x, y))] || !inside((x, y)) {
                continue;
            }
            let h = walkable(&floor, (x - 1, y)) && walkable(&floor, (x + 1, y)) && !walkable(&floor, (x, y - 1)) && !walkable(&floor, (x, y + 1));
            let v = walkable(&floor, (x, y - 1)) && walkable(&floor, (x, y + 1)) && !walkable(&floor, (x - 1, y)) && !walkable(&floor, (x + 1, y));
            if (h || v) && rng.f64() < braid {
                floor[idx((x, y))] = true;
            }
        }
    }
    floor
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
