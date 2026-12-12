//! Conditional movement (the `movement` / `movement-compound` scenarios).
//!
//! Each cell carries a conduit (entry/exit direction) and signals. After the
//! rollout tick a step whose action equals the entry is redirected to the exit
//! when the signals match. On Python-sized maps the tile table is generated
//! exactly like `MovementArena`; on large maps tiles are derived lazily from a
//! hash of (seed, cell) so nothing is materialised.

use serde_json::{json, Value};

use crate::geom::{linear, pjson, Point, Size, DIRECTIONS};
use crate::pyrand::PyRandom;

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub entry: u8,
    pub exit: u8,
    pub local: u8,
    pub remote: u8,
    pub glossy: bool,
    pub source: u8,
    pub sink: u8,
}

#[derive(Clone, Debug)]
pub struct Motion {
    pub compound: bool,
    pub changed: bool,
    pub rollout_tick: u32,
    seed: i128,
    table: Option<Vec<Tile>>,
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl Motion {
    /// Exact Python table (iterates all cells; use for maps up to ~1M cells).
    pub fn python(seed: i128, turns: u32, size: Size, compound: bool, changed: bool) -> Self {
        let mut rng = PyRandom::new(seed ^ 0x7469_6C65);
        let levels = if compound { 2 } else { 3 };
        let total = crate::geom::cell_count(size) as usize;
        let mut table = Vec::with_capacity(total);
        for _ in 0..total {
            let pick = rng.sample_indices(6, 2);
            let local = rng.randrange(levels) as u8;
            let remote = rng.randrange(levels) as u8;
            let glossy = rng.choice_index(2) == 1;
            let (source, sink) = if compound {
                (rng.randrange(2) as u8, rng.randrange(2) as u8)
            } else {
                (0, 0)
            };
            table.push(Tile {
                entry: pick[0] as u8,
                exit: pick[1] as u8,
                local,
                remote,
                glossy,
                source,
                sink,
            });
        }
        Motion {
            compound,
            changed,
            rollout_tick: turns / 2,
            seed,
            table: Some(table),
        }
    }

    /// Lazy hashed tiles for large maps (same distribution, different values).
    pub fn hashed(seed: i128, turns: u32, compound: bool, changed: bool) -> Self {
        Motion {
            compound,
            changed,
            rollout_tick: turns / 2,
            seed,
            table: None,
        }
    }

    pub fn tile(&self, p: Point, size: Size) -> Tile {
        let index = linear(p, size);
        if let Some(table) = &self.table {
            return table[index as usize];
        }
        let h = splitmix(splitmix(self.seed as u64 ^ 0x7469_6C65) ^ index);
        let entry = (h % 6) as u8;
        let exit = ((entry as u64 + 1 + (h >> 8) % 5) % 6) as u8;
        let levels = if self.compound { 2 } else { 3 };
        Tile {
            entry,
            exit,
            local: ((h >> 16) % levels) as u8,
            remote: ((h >> 24) % levels) as u8,
            glossy: (h >> 32) & 1 == 1,
            source: ((h >> 33) & 1) as u8,
            sink: ((h >> 34) & 1) as u8,
        }
    }

    /// Redirected action for a step from `p` at `tick`.
    pub fn redirect<'a>(&self, p: Point, size: Size, tick: u32, action: &'a str) -> &'a str {
        if !self.changed || tick < self.rollout_tick {
            return action;
        }
        let t = self.tile(p, size);
        let entry = DIRECTIONS[t.entry as usize].0;
        if entry == action && t.local == t.remote && (!self.compound || t.source == t.sink) {
            return DIRECTIONS[t.exit as usize].0;
        }
        action
    }

    pub fn tile_json(&self, p: Point, size: Size) -> Value {
        let t = self.tile(p, size);
        let mut v = json!({
            "position": pjson(p),
            "conduit": {"entry": DIRECTIONS[t.entry as usize].0, "exit": DIRECTIONS[t.exit as usize].0},
            "signal": {"local": t.local, "remote": t.remote},
            "texture": if t.glossy { "glossy" } else { "dull" },
        });
        if self.compound {
            v["clock"] = json!({"source": t.source, "sink": t.sink});
        }
        v
    }
}
