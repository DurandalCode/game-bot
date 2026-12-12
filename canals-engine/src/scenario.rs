//! A scenario is pure data: board, roster, start values, static rule parameters and the hidden
//! schedule of rule shifts. Changing the experiment never requires touching the engine core.

use crate::model::{Pos, RuleValues};
use crate::rules::CanalsParams;
use crate::terrain::{lattice_spawns, Explicit, Procedural, Terrain};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TerrainSpec {
    Explicit(Explicit),
    Procedural(Procedural),
}

impl TerrainSpec {
    pub fn build(&self) -> Box<dyn Terrain> {
        match self {
            TerrainSpec::Explicit(e) => Box::new(e.clone()),
            TerrainSpec::Procedural(p) => Box::new(p.clone()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scenario {
    pub match_id: String,
    pub seed: u64,
    pub turns: u32,
    pub tick_ms: u64,
    pub players: Vec<String>,
    pub homes: Vec<Pos>,
    pub start_charge: i64,
    pub start_points: i64,
    pub initial_rules: RuleValues,
    /// Hidden schedule, known only to the arbiter: tick → changed rule values.
    /// `contract: 2` renames the arena field `sites` → `relays`.
    pub schedule: BTreeMap<u32, BTreeMap<String, i64>>,
    pub params: CanalsParams,
    pub terrain: TerrainSpec,
}

impl Scenario {
    /// The Canals series schedule from the reports: income 5/2 → 1/7 → 8/2, link cost 4 → 7,
    /// `sites` → `relays`. Ticks are drawn per seed in the same bands as in datssol-report.md.
    pub fn canals_series_schedule(seed: u64) -> BTreeMap<u32, BTreeMap<String, i64>> {
        let r = |salt: u64, lo: u32, hi: u32| lo + (crate::terrain::splitmix(seed ^ (salt << 40)) % (hi - lo + 1) as u64) as u32;
        let mut s = BTreeMap::new();
        s.insert(r(1, 29, 35), BTreeMap::from([("clay_yield".into(), 1), ("chalk_yield".into(), 7)]));
        s.insert(r(2, 75, 81), BTreeMap::from([("link_cost".into(), 7)]));
        s.insert(r(3, 98, 102), BTreeMap::from([("contract".into(), 2)]));
        s.insert(r(4, 125, 131), BTreeMap::from([("clay_yield".into(), 8), ("chalk_yield".into(), 2)]));
        s
    }

    /// A generated world of any size (our generator, not the original one).
    pub fn generated(seed: u64, w: i32, h: i32, players: Vec<String>, turns: u32, with_shifts: bool) -> Scenario {
        let homes = lattice_spawns(w, h, players.len());
        let mut t = Procedural::new(w, h, seed);
        for &p in &homes {
            t.place_home(p);
        }
        Scenario {
            match_id: format!("generated-{w}x{h}-{seed}"),
            seed,
            turns,
            tick_ms: 600,
            players,
            homes,
            start_charge: 10,
            start_points: 0,
            initial_rules: RuleValues::default(),
            schedule: if with_shifts { Self::canals_series_schedule(seed) } else { BTreeMap::new() },
            params: CanalsParams::default(),
            terrain: TerrainSpec::Procedural(t),
        }
    }

    /// Cyclic start shift used in the series: seed k moves every player one lattice slot.
    pub fn rotate_spawns(&mut self, by: usize) {
        let n = self.homes.len();
        if n > 0 {
            self.homes.rotate_left(by % n);
        }
        if let TerrainSpec::Procedural(p) = &mut self.terrain {
            p.overrides.clear();
            for &h in &self.homes {
                p.place_home(h);
            }
        }
    }
}
