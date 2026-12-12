//! Sparse terrain.
//!
//! The board is never stored densely. `Procedural` derives every cell from `(seed, x, y)` with a
//! hash, so creating a 378×378 world costs O(players), and only overrides (homes) are kept in a
//! map. `Explicit` holds a finite cell list, used when replaying a journal's `start.terrain`.

use crate::model::{Cell, Kind, Pos};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub trait Terrain: Send + Sync {
    fn size(&self) -> (i32, i32);
    /// `None` means a canal / blocked cell that cannot hold a relay.
    fn cell(&self, p: Pos) -> Option<Cell>;
    fn in_bounds(&self, p: Pos) -> bool {
        let (w, h) = self.size();
        p.0 >= 0 && p.1 >= 0 && p.0 < w && p.1 < h
    }
    /// Approximate resident bytes, for the memory report.
    fn heap_bytes(&self) -> usize;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Explicit {
    pub w: i32,
    pub h: i32,
    pub cells: HashMap<Pos, Cell>,
}

impl Explicit {
    /// Build from journal rows `[x, y, "clay"|"chalk", a, b]`; later rows override earlier ones,
    /// which is how the journals append the home overrides at the end of the list.
    pub fn from_rows(rows: &[serde_json::Value]) -> Explicit {
        let mut cells = HashMap::new();
        let (mut w, mut h) = (0, 0);
        for r in rows {
            let x = r[0].as_i64().unwrap() as i32;
            let y = r[1].as_i64().unwrap() as i32;
            let kind = if r[2].as_str() == Some("clay") { Kind::Clay } else { Kind::Chalk };
            let a = r[3].as_i64().unwrap_or(5) as i32;
            let b = r[4].as_i64().unwrap_or(0) as i32;
            cells.insert((x, y), Cell { kind, a, b });
            w = w.max(x + 1);
            h = h.max(y + 1);
        }
        Explicit { w, h, cells }
    }
    pub fn to_rows(&self) -> Vec<serde_json::Value> {
        let mut v: Vec<_> = self.cells.iter().collect();
        v.sort_by_key(|(p, _)| (p.1, p.0));
        v.into_iter()
            .map(|(p, c)| serde_json::json!([p.0, p.1, kind_str(c.kind), c.a, c.b]))
            .collect()
    }
}

pub fn kind_str(k: Kind) -> &'static str {
    match k {
        Kind::Clay => "clay",
        Kind::Chalk => "chalk",
    }
}

impl Terrain for Explicit {
    fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }
    fn cell(&self, p: Pos) -> Option<Cell> {
        self.cells.get(&p).copied()
    }
    fn heap_bytes(&self) -> usize {
        self.cells.capacity() * (std::mem::size_of::<Pos>() + std::mem::size_of::<Cell>() + 8)
    }
}

/// Our own seeded generator (the original Canals generator was not read). Proportions follow
/// the observed 24×18 maps: ≈11 % canals, ≈54 % clay, `a` in 3..=6, `b` in 0..=11.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Procedural {
    pub w: i32,
    pub h: i32,
    pub seed: u64,
    pub canal_per_mille: u32,
    pub clay_per_mille: u32,
    pub overrides: HashMap<Pos, Option<Cell>>,
}

pub fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Procedural {
    pub fn new(w: i32, h: i32, seed: u64) -> Self {
        Procedural { w, h, seed, canal_per_mille: 110, clay_per_mille: 540, overrides: HashMap::new() }
    }
    fn hash(&self, p: Pos, salt: u64) -> u64 {
        splitmix(self.seed ^ splitmix(((p.0 as u64) << 32) ^ (p.1 as u64 & 0xffff_ffff) ^ (salt << 56)))
    }
    /// Homes are clay with `a = 6, b = 0`, as in every journal start.
    pub fn place_home(&mut self, p: Pos) {
        self.overrides.insert(p, Some(Cell { kind: Kind::Clay, a: 6, b: 0 }));
        for (dx, dy) in crate::model::N4 {
            let n = (p.0 + dx, p.1 + dy);
            if self.in_bounds(n) && self.cell(n).is_none() {
                // keep every home expandable
                self.overrides.insert(n, Some(Cell { kind: Kind::Chalk, a: 4, b: 0 }));
            }
        }
    }
}

impl Terrain for Procedural {
    fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }
    fn cell(&self, p: Pos) -> Option<Cell> {
        if !self.in_bounds(p) {
            return None;
        }
        if let Some(c) = self.overrides.get(&p) {
            return *c;
        }
        let r = self.hash(p, 1);
        if (r % 1000) < self.canal_per_mille as u64 {
            return None;
        }
        let kind = if ((r >> 10) % 1000) < self.clay_per_mille as u64 { Kind::Clay } else { Kind::Chalk };
        let a = 3 + ((r >> 20) % 4) as i32;
        let b = ((r >> 30) % 12) as i32;
        Some(Cell { kind, a, b })
    }
    fn heap_bytes(&self) -> usize {
        self.overrides.capacity() * (std::mem::size_of::<Pos>() + std::mem::size_of::<Option<Cell>>() + 8)
    }
}

/// Start positions on a regular lattice, the 24×18 layout generalised: columns at
/// ≈{2, 8, 15, 21}/24 of the width and rows at ≈{2, 8, 15}/18 of the height.
pub fn lattice_spawns(w: i32, h: i32, n: usize) -> Vec<Pos> {
    let fx = [2.0 / 24.0, 8.0 / 24.0, 15.0 / 24.0, 21.0 / 24.0];
    let fy = [2.0 / 18.0, 8.0 / 18.0, 15.0 / 18.0];
    let mut v = Vec::new();
    for y in fy {
        for x in fx {
            v.push(((x * w as f64).floor() as i32, (y * h as f64).floor() as i32));
        }
    }
    if n > v.len() {
        // larger rosters: finer lattice
        let cols = ((n as f64).sqrt().ceil() as i32).max(1);
        let rows = ((n as i32) + cols - 1) / cols;
        v.clear();
        for r in 0..rows {
            for c in 0..cols {
                v.push(((2 * c + 1) * w / (2 * cols), (2 * r + 1) * h / (2 * rows)));
            }
        }
    }
    v.truncate(n);
    v
}
