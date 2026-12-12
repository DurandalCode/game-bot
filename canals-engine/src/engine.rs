//! Engine core: world state, tick loop, schedule application, journals.
//! The core knows nothing about yields, costs or durability; those live in `rules.rs`.

use crate::journal::{ArbiterLog, MatchLog};
use crate::model::{Plan, Pos, Relay, RuleValues};
use crate::rules::{LedgerEntry, Rules, StepReport};
use crate::scenario::Scenario;
use crate::terrain::Terrain;
use serde::Serialize;
use std::collections::HashMap;

pub struct World {
    pub tick: u32,
    pub players: Vec<String>,
    pub homes: Vec<Pos>,
    pub terrain: Box<dyn Terrain>,
    /// sparse: only occupied cells are stored
    pub relays: HashMap<Pos, Relay>,
    pub charge: Vec<i64>,
    pub points: Vec<i64>,
    pub rules: RuleValues,
}

impl World {
    pub fn from_scenario(s: &Scenario) -> World {
        let terrain = s.terrain.build();
        let mut relays = HashMap::new();
        for (i, h) in s.homes.iter().enumerate() {
            let a = terrain.cell(*h).map(|c| c.a as i64).unwrap_or(6);
            relays.insert(*h, Relay { owner: i, hp: s.params.durability.cap(a), built: -1, last_service: -1, home: true });
        }
        let n = s.players.len();
        World {
            tick: 0,
            players: s.players.clone(),
            homes: s.homes.clone(),
            terrain,
            relays,
            charge: vec![s.start_charge; n],
            points: vec![s.start_points; n],
            rules: s.initial_rules.clone(),
        }
    }
    pub fn relay_counts(&self) -> Vec<usize> {
        let mut c = vec![0; self.players.len()];
        for r in self.relays.values() {
            c[r.owner] += 1;
        }
        c
    }
    pub fn heap_bytes(&self) -> usize {
        self.terrain.heap_bytes()
            + self.relays.capacity() * (std::mem::size_of::<Pos>() + std::mem::size_of::<Relay>() + 8)
    }
}

/// What one player is allowed to see. Rule values are never included; the player learns them
/// only from its own settlement statement (`ledger`), which arrives one tick later.
#[derive(Clone, Debug, Serialize)]
pub struct Observation {
    pub tick: u32,
    pub size: (i32, i32),
    pub player: String,
    pub home: Pos,
    pub points: i64,
    pub charge: i64,
    /// field name depends on contract: `sites` (1) or `relays` (2)
    pub contract_field: &'static str,
    pub own: Vec<(Pos, i64)>,
    pub enemy: Vec<Pos>,
    /// buildable free cells adjacent to own relays, with their kind
    pub frontier: Vec<(Pos, crate::model::Kind)>,
    pub ledger: Vec<LedgerEntry>,
}

pub struct Engine {
    pub scenario: Scenario,
    pub world: World,
    pub rules: Box<dyn Rules>,
    pub log: MatchLog,
    pub arbiter: ArbiterLog,
    last_ledger: Vec<Vec<LedgerEntry>>,
    pub clock: &'static str,
}

impl Engine {
    pub fn new(scenario: Scenario, rules: Box<dyn Rules>, clock: &'static str) -> Engine {
        let world = World::from_scenario(&scenario);
        let log = MatchLog::start(&scenario, &world, clock);
        let arbiter = ArbiterLog::start(&scenario, rules.name());
        let n = scenario.players.len();
        let mut log = log;
        for p in &scenario.players {
            log.ledger(0, p, &[]);
        }
        Engine { scenario, world, rules, log, arbiter, last_ledger: vec![Vec::new(); n], clock }
    }

    pub fn finished(&self) -> bool {
        self.world.tick >= self.scenario.turns
    }

    /// Apply hidden schedule entries that take effect at the current tick (before resolution).
    fn apply_schedule(&mut self, log: bool) {
        if let Some(ch) = self.scenario.schedule.get(&self.world.tick).cloned() {
            self.world.rules.apply(&ch);
            if log {
                self.arbiter.rule_change(self.world.tick, &ch, &self.world.rules);
            }
        }
    }

    pub fn observe(&self, i: usize) -> Observation {
        let w = &self.world;
        let mut own = Vec::new();
        let mut enemy = Vec::new();
        for (p, r) in &w.relays {
            if r.owner == i {
                own.push((*p, r.hp));
            } else {
                enemy.push(*p);
            }
        }
        own.sort();
        enemy.sort();
        self.observation(i, own, enemy)
    }

    /// Local bot views for a full lobby. The bots can only disrupt adjacent relays.
    pub fn observe_local_bots(&self) -> Vec<Observation> {
        let w = &self.world;
        let mut own = vec![Vec::new(); w.players.len()];
        for (&pos, relay) in &w.relays {
            own[relay.owner].push((pos, relay.hp));
        }
        own.into_iter().enumerate().map(|(i, mut own)| {
            own.sort();
            let mut enemy = Vec::new();
            for &((x, y), _) in &own {
                for (dx, dy) in crate::model::N4 {
                    let q = (x + dx, y + dy);
                    if w.relays.get(&q).is_some_and(|r| r.owner != i) {
                        enemy.push(q);
                    }
                }
            }
            enemy.sort();
            enemy.dedup();
            self.observation(i, own, enemy)
        }).collect()
    }

    fn observation(&self, i: usize, own: Vec<(Pos, i64)>, enemy: Vec<Pos>) -> Observation {
        let w = &self.world;
        let mut frontier = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (p, _) in &own {
            for (dx, dy) in crate::model::N4 {
                let q = (p.0 + dx, p.1 + dy);
                if !w.relays.contains_key(&q) && seen.insert(q) {
                    if let Some(c) = w.terrain.cell(q) {
                        frontier.push((q, c.kind));
                    }
                }
            }
        }
        frontier.sort_by_key(|(p, _)| *p);
        Observation {
            tick: w.tick,
            size: w.terrain.size(),
            player: w.players[i].clone(),
            home: w.homes[i],
            points: w.points[i],
            charge: w.charge[i],
            contract_field: if self.current_contract() >= 2 { "relays" } else { "sites" },
            own,
            enemy,
            frontier,
            ledger: self.last_ledger[i].clone(),
        }
    }

    /// Contract generation visible at the start of the current tick.
    pub fn current_contract(&self) -> i64 {
        let mut c = self.scenario.initial_rules.contract;
        for (t, ch) in &self.scenario.schedule {
            if *t <= self.world.tick {
                if let Some(v) = ch.get("contract") {
                    c = *v;
                }
            }
        }
        c
    }

    /// Resolve the current tick with at most one plan per player and advance.
    pub fn step(&mut self, plans: &[Option<Plan>], accept_order: &[usize], timing: (f64, f64)) -> StepReport {
        self.advance(plans, Some((accept_order, timing)))
    }

    /// Advance using the same settlement and ledger without accumulating match journals.
    pub fn step_unlogged(&mut self, plans: &[Option<Plan>]) -> StepReport {
        self.advance(plans, None)
    }

    fn advance(&mut self, plans: &[Option<Plan>], journal: Option<(&[usize], (f64, f64))>) -> StepReport {
        self.apply_schedule(journal.is_some());
        let t = self.world.tick;
        let rep = self.rules.step(&mut self.world, plans);
        if let Some((accept_order, timing)) = journal {
            self.log.frame(t, &self.world, &rep, accept_order, timing, self.clock);
            self.arbiter.tick(t, &self.world, &rep);
        }
        for (i, l) in rep.ledger.iter().enumerate() {
            self.last_ledger[i] = l.clone();
            if journal.is_some() && t + 1 < self.scenario.turns {
                self.log.ledger(t + 1, &self.world.players[i], l);
            }
        }
        self.world.tick += 1;
        if journal.is_some() && self.finished() {
            self.log.finish(&self.world);
        }
        rep
    }
}
