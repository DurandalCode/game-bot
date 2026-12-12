//! World layouts: how seats, obstacles and food are placed and replenished.
//!
//! `Py*` layouts reproduce the Python arenas call-for-call so journals can be
//! replayed exactly. `Sparse` is the large-map layout: it never enumerates
//! the grid and draws free cells by rejection with bounds/occupancy checks.

use std::collections::{BTreeMap, HashSet};

use crate::geom::{ball_offsets, cell_count, inside, linear, unlinear, FreeIndex, Point, Size};
use crate::pyrand::PyRandom;

#[derive(Clone, Debug)]
pub enum Layout {
    /// `game_bot.arena.Arena` (16×16×6 by default, `food_count` uniform food).
    PyArena,
    /// `game_bot.live_match.SharedArena` (32×32×8, food hotspots).
    PyShared { feeding: HashSet<Point> },
    /// `large_arena.LargeArena` from the 64×64×12 series.
    PyLarge {
        hotspots: Vec<Point>,
        cells_total: u64,
    },
    /// Sparse large map (default for 300×300×90).
    Sparse {
        centers: Vec<Point>,
        hotspot: Vec<Point>,
        share: f64,
    },
}

pub const SEATS16: [Point; 4] = [[2, 2, 2], [13, 2, 2], [13, 13, 3], [2, 13, 3]];
pub const SHARED_CENTERS: [Point; 3] = [[9, 9, 3], [22, 10, 4], [16, 23, 3]];

pub fn large_centers() -> Vec<Point> {
    let mut out = Vec::new();
    for z in [3, 8] {
        for y in [11, 32, 52] {
            for x in [8, 24, 40, 56] {
                out.push([x, y, z]);
            }
        }
    }
    out
}

pub fn ball_cells(centers: &[Point], radius: i32, size: Size) -> HashSet<Point> {
    let offsets = ball_offsets(radius);
    let mut cells = HashSet::new();
    for c in centers {
        for o in &offsets {
            let p = [c[0] + o[0], c[1] + o[1], c[2] + o[2]];
            if inside(p, size) {
                cells.insert(p);
            }
        }
    }
    cells
}

pub fn shared_spawn_points(seed: i128) -> Vec<Point> {
    let mut pts = Vec::new();
    for z in [2, 5] {
        for y in [4, 12, 20, 27] {
            for x in [4, 12, 20, 27] {
                pts.push([x, y, z]);
            }
        }
    }
    PyRandom::new(seed).shuffle(&mut pts);
    pts
}

/// Seat centres for the sparse layout: a regular grid that fits `n` seats.
pub fn sparse_centers(size: Size, n: usize) -> Vec<Point> {
    let n = n.max(1);
    // Prefer 2 vertical layers (like the 64×64×12 series) and a near-square grid.
    let layers = if n >= 2 && size[2] >= 6 { 2 } else { 1 };
    let per_layer = n.div_ceil(layers);
    let mut nx = (per_layer as f64 * size[0] as f64 / size[1] as f64)
        .sqrt()
        .ceil() as usize;
    nx = nx.max(1);
    let ny = per_layer.div_ceil(nx);
    let mut out = Vec::new();
    for l in 0..layers {
        let z = ((2 * l + 1) as i64 * size[2] as i64 / (2 * layers as i64)) as i32;
        for j in 0..ny {
            for i in 0..nx {
                let x = ((2 * i + 1) as i64 * size[0] as i64 / (2 * nx as i64)) as i32;
                let y = ((2 * j + 1) as i64 * size[1] as i64 / (2 * ny as i64)) as i32;
                out.push([x, y, z]);
            }
        }
    }
    out.truncate(n);
    out
}

/// Obstacles for the Python base arena: `sample(cells far from spawns, count)`.
pub fn py_obstacles(
    rng: &mut PyRandom,
    size: Size,
    spawns: &[Point],
    count: usize,
) -> HashSet<Point> {
    let mut excluded: Vec<u64> = ball_cells(spawns, 2, size)
        .into_iter()
        .map(|p| linear(p, size))
        .collect();
    excluded.sort_unstable();
    let index = FreeIndex {
        size,
        blocked: &excluded,
    };
    rng.sample_indices(index.len() as usize, count)
        .into_iter()
        .map(|k| index.nth(k as u64))
        .collect()
}

// `distance(cell, spawn) > 2` in Python uses plain Manhattan distance, so the
// excluded set equals the union of radius-2 balls built by `ball_cells`.

/// Free cells materialised in cells order (only for small Python layouts).
pub fn free_list(size: Size, blocked: &HashSet<Point>) -> Vec<Point> {
    let total = cell_count(size);
    let mut out = Vec::with_capacity(total as usize);
    for i in 0..total {
        let p = unlinear(i, size);
        if !blocked.contains(&p) {
            out.push(p);
        }
    }
    out
}

pub fn food_kind(rng: &mut PyRandom) -> u8 {
    if rng.randrange(4) == 0 {
        5
    } else {
        1
    }
}

/// Uniform random cell drawn coordinate by coordinate.
pub fn random_cell(rng: &mut PyRandom, size: Size) -> Point {
    [
        rng.randbelow(size[0] as u64) as i32,
        rng.randbelow(size[1] as u64) as i32,
        rng.randbelow(size[2] as u64) as i32,
    ]
}

pub fn sparse_obstacles(
    rng: &mut PyRandom,
    size: Size,
    seats: &[Point],
    count: usize,
    clearance: i32,
) -> HashSet<Point> {
    let excluded = ball_cells(seats, clearance, size);
    let capacity = cell_count(size) as usize - excluded.len();
    let count = count.min(capacity / 2);
    let mut obstacles = HashSet::with_capacity(count);
    while obstacles.len() < count {
        let p = random_cell(rng, size);
        if !excluded.contains(&p) {
            obstacles.insert(p);
        }
    }
    obstacles
}

pub type FoodMap = BTreeMap<Point, u8>;
