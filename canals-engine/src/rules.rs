//! Game mechanics behind a trait. The engine core (`engine.rs`) only publishes ticks, collects
//! one plan per player and asks the rules to resolve the tick. A different mechanic is a new
//! `Rules` implementation or different `CanalsParams`, never an edit of the core.

use crate::engine::World;
use crate::model::{ActionKind, Kind, Plan, Pos, Relay, N4};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// One line of a player's settlement statement (`visible_ledger` in the journals).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub key: String,
    pub value: i64,
    pub id: String,
    pub tick: i64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Death {
    pub at: (i32, i32),
    pub owner: usize,
    pub cause: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct StepReport {
    pub refused: Vec<usize>,
    pub contested: Vec<usize>,
    pub invalid: Vec<(usize, &'static str)>,
    pub ledger: Vec<Vec<LedgerEntry>>,
    pub deaths: Vec<Death>,
}

pub trait Rules: Send + Sync {
    fn name(&self) -> &'static str;
    /// Resolve one tick. `plans[i]` is the single accepted plan of player `i`, if any.
    fn step(&self, w: &mut World, plans: &[Option<Plan>]) -> StepReport;
    /// Validate a plan at submission time (HTTP `errors`); the tick itself may still refuse it.
    fn precheck(&self, w: &World, player: usize, plan: &Plan) -> Result<(), String>;
}

/// Durability model. Fitted globally on all journals; see RULES.md for the evidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Durability {
    /// hp of a fresh relay = hp_base + hp_per_a * a
    pub hp_base: i64,
    pub hp_per_a: i64,
    /// ceiling for repairs = cap_base + cap_per_a * a (never below the fresh hp)
    pub cap_base: i64,
    pub cap_per_a: i64,
    /// hp restored by one service; 0 restores to the ceiling
    pub heal: i64,
    /// hp removed by one disrupt
    pub damage: i64,
    /// wear: `idle_wear` hp per tick once the relay was not serviced for more than
    /// `idle_grace_base + idle_grace_per_a * a` ticks
    pub idle_wear: i64,
    pub idle_grace_base: i64,
    pub idle_grace_per_a: i64,
    /// wear: `phase_wear` hp on ticks where (tick + b) % phase_period == phase_offset
    pub phase_wear: i64,
    pub phase_period: i64,
    pub phase_offset: i64,
}

impl Default for Durability {
    fn default() -> Self {
        // Selected by `canals fit` over every journal that carries a start state (see REPORT.md).
        Durability {
            hp_base: 4,
            hp_per_a: 1,
            cap_base: 4,
            cap_per_a: 1,
            heal: 3,
            damage: 4,
            idle_wear: 0,
            idle_grace_base: 0,
            idle_grace_per_a: 0,
            phase_wear: 0,
            phase_period: 12,
            phase_offset: 0,
        }
    }
}

impl Durability {
    pub fn fresh(&self, a: i64) -> i64 {
        (self.hp_base + self.hp_per_a * a).max(1)
    }
    pub fn cap(&self, a: i64) -> i64 {
        (self.cap_base + self.cap_per_a * a).max(self.fresh(a))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanalsParams {
    pub service_cost: i64,
    pub disrupt_cost: i64,
    pub charge_cap: i64,
    pub regen_base: i64,
    pub regen_per_relays: i64,
    pub relay_cap: usize,
    pub durability: Durability,
}

impl Default for CanalsParams {
    fn default() -> Self {
        CanalsParams {
            service_cost: 2,
            disrupt_cost: 3,
            charge_cap: 18,
            regen_base: 2,
            regen_per_relays: 4,
            relay_cap: 9,
            durability: Durability::default(),
        }
    }
}

pub struct CanalsRules {
    pub p: CanalsParams,
}

fn adjacent_owned(w: &World, at: Pos, owner: usize) -> bool {
    N4.iter().any(|(dx, dy)| w.relays.get(&(at.0 + dx, at.1 + dy)).map_or(false, |r| r.owner == owner))
}

impl Rules for CanalsRules {
    fn name(&self) -> &'static str {
        "canals-v1"
    }

    fn precheck(&self, w: &World, player: usize, plan: &Plan) -> Result<(), String> {
        match (plan.action, plan.at) {
            (ActionKind::Hold, _) => Ok(()),
            (_, None) => Err("invalid path".into()),
            (_, Some(at)) if !w.terrain.in_bounds(at) => Err("position out of bounds".into()),
            (ActionKind::Link, Some(at)) => {
                if w.terrain.cell(at).is_none() {
                    Err("cell is not buildable".into())
                } else if !adjacent_owned(w, at, player) {
                    Err("link must be adjacent to an own relay".into())
                } else {
                    Ok(())
                }
            }
            (ActionKind::Service, Some(at)) => match w.relays.get(&at) {
                Some(r) if r.owner == player => Ok(()),
                _ => Err("no own relay at position".into()),
            },
            (ActionKind::Disrupt, Some(at)) => match w.relays.get(&at) {
                Some(r) if r.owner != player && adjacent_owned(w, at, player) => Ok(()),
                _ => Err("no adjacent enemy relay at position".into()),
            },
        }
    }

    fn step(&self, w: &mut World, plans: &[Option<Plan>]) -> StepReport {
        let n = w.players.len();
        let t = w.tick as i64;
        let d = &self.p.durability;
        let mut rep = StepReport { ledger: vec![Vec::new(); n], ..Default::default() };
        let counts_before = w.relay_counts();

        // 1. links: cost check, contested cells, validity
        let mut want: HashMap<Pos, Vec<usize>> = HashMap::new();
        for (i, p) in plans.iter().enumerate() {
            if let Some(Plan { action: ActionKind::Link, at: Some(at) }) = p {
                if w.charge[i] < w.rules.link_cost {
                    rep.refused.push(i);
                } else {
                    want.entry(*at).or_default().push(i);
                }
            }
        }
        let mut cells: Vec<_> = want.into_iter().collect();
        cells.sort_by_key(|(p, _)| (p.1, p.0));
        for (at, bs) in cells {
            if bs.len() > 1 {
                rep.contested.extend(bs);
                continue;
            }
            let i = bs[0];
            let valid = w.terrain.cell(at).is_some()
                && !w.relays.contains_key(&at)
                && adjacent_owned(w, at, i)
                && counts_before[i] < self.p.relay_cap;
            if !valid {
                rep.invalid.push((i, "link target not buildable"));
                continue;
            }
            w.charge[i] -= w.rules.link_cost;
            rep.ledger[i].push(LedgerEntry { key: "link_cost".into(), value: w.rules.link_cost, id: String::new(), tick: t });
            let a = w.terrain.cell(at).unwrap().a as i64;
            w.relays.insert(at, Relay { owner: i, hp: d.fresh(a), built: t, last_service: t, home: false });
        }

        // 2. services and disrupts (all paid first, applied together)
        let mut heals: HashMap<Pos, i64> = HashMap::new();
        let mut hits: HashMap<Pos, i64> = HashMap::new();
        for (i, p) in plans.iter().enumerate() {
            match p {
                Some(Plan { action: ActionKind::Service, at: Some(at) }) => {
                    if w.relays.get(at).map_or(false, |r| r.owner == i) && w.charge[i] >= self.p.service_cost {
                        w.charge[i] -= self.p.service_cost;
                        *heals.entry(*at).or_default() += 1;
                    } else {
                        rep.invalid.push((i, "service target"));
                    }
                }
                Some(Plan { action: ActionKind::Disrupt, at: Some(at) }) => {
                    let ok = w.relays.get(at).map_or(false, |r| r.owner != i) && adjacent_owned(w, *at, i);
                    if ok && w.charge[i] >= self.p.disrupt_cost {
                        w.charge[i] -= self.p.disrupt_cost;
                        *hits.entry(*at).or_default() += 1;
                    } else {
                        rep.invalid.push((i, "disrupt target"));
                    }
                }
                _ => {}
            }
        }

        // 3. durability: service, wear, damage
        let terrain = &w.terrain;
        for (at, r) in w.relays.iter_mut() {
            let c = terrain.cell(*at).unwrap();
            let (a, b) = (c.a as i64, c.b as i64);
            if let Some(k) = heals.get(at) {
                let cap = d.cap(a);
                r.hp = if d.heal == 0 { cap } else { (r.hp + d.heal * k).min(cap) };
                r.last_service = t;
            }
            if !r.home && r.built < t {
                let idle = t - r.last_service;
                if d.idle_wear > 0 && idle > d.idle_grace_base + d.idle_grace_per_a * a {
                    r.hp -= d.idle_wear;
                }
                if d.phase_wear > 0 && (t + b).rem_euclid(d.phase_period) == d.phase_offset {
                    r.hp -= d.phase_wear;
                }
            }
            if let Some(k) = hits.get(at) {
                r.hp -= d.damage * k;
            }
        }
        let mut dead: Vec<Pos> = w.relays.iter().filter(|(_, r)| r.hp <= 0 && !r.home).map(|(p, _)| *p).collect();
        dead.sort_by_key(|p| (p.1, p.0));
        for p in dead {
            let r = w.relays.remove(&p).unwrap();
            rep.deaths.push(Death { at: p, owner: r.owner, cause: if hits.contains_key(&p) { "disrupt" } else { "wear" } });
        }

        // 4. network break: relays not connected to their owner's home vanish
        let mut alive: HashSet<Pos> = HashSet::with_capacity(w.relays.len());
        for i in 0..n {
            let h = w.homes[i];
            if !w.relays.contains_key(&h) {
                continue;
            }
            let mut st = vec![h];
            alive.insert(h);
            while let Some(c) = st.pop() {
                for (dx, dy) in N4 {
                    let q = (c.0 + dx, c.1 + dy);
                    if !alive.contains(&q) && w.relays.get(&q).map_or(false, |r| r.owner == i) {
                        alive.insert(q);
                        st.push(q);
                    }
                }
            }
        }
        if alive.len() != w.relays.len() {
            let mut cut: Vec<Pos> = w.relays.keys().filter(|p| !alive.contains(p)).copied().collect();
            cut.sort_by_key(|p| (p.1, p.0));
            for p in cut {
                let r = w.relays.remove(&p).unwrap();
                rep.deaths.push(Death { at: p, owner: r.owner, cause: "disconnected" });
            }
        }

        // 5. settlement: income per connected relay, charge regeneration with ceiling
        let mut cnt = vec![0i64; n];
        let mut by_kind = vec![[0i64; 2]; n];
        for (at, r) in &w.relays {
            cnt[r.owner] += 1;
            let k = w.terrain.cell(*at).unwrap().kind;
            by_kind[r.owner][if k == Kind::Chalk { 0 } else { 1 }] += 1;
        }
        for i in 0..n {
            let inc = by_kind[i][0] * w.rules.chalk_yield + by_kind[i][1] * w.rules.clay_yield;
            w.points[i] += inc;
            w.charge[i] = (w.charge[i] + self.p.regen_base + cnt[i] / self.p.regen_per_relays).min(self.p.charge_cap);
            if by_kind[i][0] > 0 {
                rep.ledger[i].push(LedgerEntry { key: "chalk_yield".into(), value: w.rules.chalk_yield, id: String::new(), tick: t });
            }
            if by_kind[i][1] > 0 {
                rep.ledger[i].push(LedgerEntry { key: "clay_yield".into(), value: w.rules.clay_yield, id: String::new(), tick: t });
            }
            for (j, e) in rep.ledger[i].iter_mut().enumerate() {
                e.id = format!("{t}:{j}");
            }
        }
        rep
    }
}
