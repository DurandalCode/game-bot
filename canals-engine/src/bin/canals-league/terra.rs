use canals_engine::engine::{Observation, World};
use canals_engine::model::{ActionKind, Plan, Pos, N4};
use canals_engine::rules::{CanalsParams, StepReport};
use canals_engine::terrain::splitmix;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Version {
    Early,
    Late,
}

#[derive(Clone, Copy)]
pub enum Goal {
    Expand,
    Bonus,
    Network,
    Raid,
    Lair,
    LairRaid,
}

#[derive(Default)]
struct Cell {
    progress: i64,
    decays_at: Option<u32>,
}

pub struct Terraform {
    delay: u32,
    lair_multiplier: i64,
    cells: HashMap<Pos, Cell>,
    lairs: BTreeMap<Pos, i64>,
    pub completed: usize,
    pub lairs_destroyed: usize,
}

fn bonus(pos: Pos) -> bool {
    pos.0.rem_euclid(7) == 0 && pos.1.rem_euclid(7) == 0
}

fn unit_score(pos: Pos) -> i64 {
    if bonus(pos) {
        15
    } else {
        10
    }
}

fn nearby(a: Pos, b: Pos, radius: i32) -> bool {
    (a.0 - b.0).abs().max((a.1 - b.1).abs()) <= radius
}

impl Terraform {
    pub fn new(world: &World, seed: u64, version: Version) -> Self {
        let (delay, lair_multiplier) = match version {
            Version::Early => (80, 10),
            Version::Late => (20, 20),
        };
        let (width, height) = world.terrain.size();
        let mut lairs = BTreeMap::new();
        for x in 0..width {
            for y in 0..height {
                let pos = (x, y);
                let salt = ((x as u64) << 32) | y as u64;
                if splitmix(seed ^ salt ^ 0x735017).rem_euclid(112) == 0
                    && world.terrain.cell(pos).is_some()
                    && !world.homes.iter().any(|home| nearby(*home, pos, 1))
                {
                    lairs.insert(pos, 100);
                }
            }
        }
        Self {
            delay,
            lair_multiplier,
            cells: HashMap::new(),
            lairs,
            completed: 0,
            lairs_destroyed: 0,
        }
    }

    pub fn start_tick(&mut self, tick: u32) {
        self.cells.retain(|_, cell| {
            if cell.decays_at.is_some_and(|start| tick >= start) {
                cell.progress = (cell.progress - 10).max(0);
            }
            cell.progress > 0
        });
    }

    pub fn prepare_observation(&self, observation: &mut Observation) {
        observation.frontier.retain(|(pos, _)| {
            !self.lairs.contains_key(pos)
                && self.cells.get(pos).is_none_or(|cell| cell.progress < 100)
        });
    }

    pub fn plan(&self, o: &Observation, goal: Goal, params: &CanalsParams) -> Plan {
        if o.charge >= params.service_cost {
            if let Some((pos, _)) = o
                .own
                .iter()
                .filter(|(pos, hp)| {
                    *pos != o.home
                        && *hp <= params.durability.damage
                        && o.enemy
                            .iter()
                            .any(|enemy| (enemy.0 - pos.0).abs() + (enemy.1 - pos.1).abs() == 1)
                })
                .min_by_key(|(pos, hp)| (*hp, *pos))
            {
                return Plan::new(ActionKind::Service, *pos);
            }
        }
        if o.charge >= params.disrupt_cost {
            if matches!(goal, Goal::Lair | Goal::LairRaid) {
                if let Some((&pos, _)) = self
                    .lairs
                    .iter()
                    .filter(|(pos, _)| {
                        o.own
                            .iter()
                            .filter(|(own, _)| nearby(*own, **pos, 2))
                            .count()
                            >= 2
                    })
                    .min_by_key(|(pos, hp)| (**hp, **pos))
                {
                    return Plan::new(ActionKind::Disrupt, pos);
                }
            }
            if matches!(goal, Goal::Raid | Goal::LairRaid) {
                if let Some(pos) = o.enemy.first() {
                    return Plan::new(ActionKind::Disrupt, *pos);
                }
            }
        }
        if o.charge >= 4 && o.own.len() < params.relay_cap {
            let priority = |pos: Pos| {
                let distance = (pos.0 - o.home.0).abs() + (pos.1 - o.home.1).abs();
                let progress = self.cells.get(&pos).map_or(0, |cell| cell.progress);
                let danger = self.lairs.keys().any(|lair| nearby(*lair, pos, 2));
                let value = match goal {
                    Goal::Expand => -(distance as i64),
                    Goal::Network => {
                        o.own
                            .iter()
                            .filter(|(p, _)| {
                                (p.0 - pos.0).abs() + (p.1 - pos.1).abs() == 1
                                    && (*p == o.home
                                        || self.cells.get(p).is_none_or(|c| c.progress < 65))
                            })
                            .count() as i64
                            * 70
                            - i64::from(distance)
                    }
                    _ => i64::from(bonus(pos)) * 80 + (100 - progress) / 5 - i64::from(distance),
                };
                let approach = matches!(goal, Goal::Lair | Goal::LairRaid)
                    && self.lairs.keys().any(|lair| nearby(*lair, pos, 3));
                (
                    value + i64::from(approach) * 55 - i64::from(danger) * 80,
                    -pos.0,
                    -pos.1,
                )
            };
            if let Some((pos, _)) = o.frontier.iter().max_by_key(|(pos, _)| priority(*pos)) {
                return Plan::new(ActionKind::Link, *pos);
            }
        }
        Plan::hold()
    }

    pub fn resolve_lairs(&mut self, world: &mut World, plans: &mut [Option<Plan>], cost: i64) {
        let mut attacks: BTreeMap<Pos, Vec<(usize, i64)>> = BTreeMap::new();
        for (seat, plan) in plans.iter_mut().enumerate() {
            let Some(Plan {
                action: ActionKind::Disrupt,
                at: Some(pos),
            }) = *plan
            else {
                continue;
            };
            if !self.lairs.contains_key(&pos) {
                continue;
            }
            *plan = Some(Plan::hold());
            let support = world
                .relays
                .iter()
                .filter(|(p, r)| r.owner == seat && nearby(**p, pos, 2))
                .count();
            if support > 0 && world.charge[seat] >= cost {
                world.charge[seat] -= cost;
                attacks
                    .entry(pos)
                    .or_default()
                    .push((seat, 5 * support as i64));
            }
        }

        self.lairs.retain(|pos, hp| {
            if let Some(attackers) = attacks.get(pos) {
                *hp -= attackers.iter().map(|(_, damage)| damage).sum::<i64>();
                if *hp <= 0 {
                    self.lairs_destroyed += 1;
                    let best = attackers
                        .iter()
                        .map(|(_, damage)| *damage)
                        .max()
                        .unwrap_or(0);
                    let winners: Vec<_> = attackers
                        .iter()
                        .filter(|(_, damage)| *damage == best)
                        .collect();
                    let award =
                        self.lair_multiplier * 100 * unit_score(*pos) / winners.len() as i64;
                    for (seat, _) in winners {
                        world.points[*seat] += award;
                    }
                    return false;
                }
            }
            *hp = (*hp + 5).min(100);
            true
        });
        for pos in self.lairs.keys() {
            for x in pos.0 - 2..=pos.0 + 2 {
                for y in pos.1 - 2..=pos.1 + 2 {
                    if let Some(relay) = world.relays.get_mut(&(x, y)) {
                        if !relay.home {
                            relay.hp -= 15;
                        }
                    }
                }
            }
        }
    }

    pub fn settle(&mut self, world: &mut World, plans: &[Option<Plan>], report: &StepReport) {
        let mut raids: HashMap<Pos, Vec<usize>> = HashMap::new();
        for (seat, plan) in plans.iter().enumerate() {
            if let Some(Plan {
                action: ActionKind::Disrupt,
                at: Some(pos),
            }) = plan
            {
                if !report.invalid.iter().any(|(i, _)| *i == seat) {
                    raids.entry(*pos).or_default().push(seat);
                }
            }
        }
        for death in &report.deaths {
            if death.cause == "disrupt" {
                if let Some(attackers) = raids.get(&death.at) {
                    let award = 100 * unit_score(death.at) / attackers.len() as i64;
                    for &seat in attackers {
                        world.points[seat] += award;
                    }
                }
            }
        }
        let mut remove = Vec::new();
        for (&pos, relay) in &world.relays {
            let cell = self.cells.entry(pos).or_default();
            if cell.decays_at.is_some_and(|start| start > world.tick - 1) {
                continue;
            }
            cell.decays_at = None;
            let progress = 5.min(100 - cell.progress);
            cell.progress += progress;
            world.points[relay.owner] += progress * unit_score(pos);
            if cell.progress == 100 {
                cell.decays_at = Some(world.tick - 1 + self.delay);
                self.completed += 1;
                if !relay.home {
                    remove.push(pos);
                }
            }
        }
        if !remove.is_empty() {
            for pos in remove {
                world.relays.remove(&pos);
            }
            let mut connected = HashSet::new();
            for (owner, &home) in world.homes.iter().enumerate() {
                let mut frontier = vec![home];
                while let Some(p) = frontier.pop() {
                    if connected.insert(p) {
                        frontier.extend(
                            N4.map(|(dx, dy)| (p.0 + dx, p.1 + dy))
                                .into_iter()
                                .filter(|q| {
                                    world
                                        .relays
                                        .get(q)
                                        .is_some_and(|relay| relay.owner == owner)
                                }),
                        );
                    }
                }
            }
            world.relays.retain(|p, _| connected.contains(p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canals_engine::scenario::Scenario;

    #[test]
    fn completed_cells_award_once_then_decay_at_the_documented_delays() {
        let scenario = Scenario::generated(17, 24, 18, vec!["bot".into()], 180, false);
        for (version, delay) in [(Version::Early, 80), (Version::Late, 20)] {
            let mut world = World::from_scenario(&scenario);
            let home = world.homes[0];
            let mut terra = Terraform::new(&world, 17, version);
            for tick in 1..=20 {
                terra.start_tick(tick - 1);
                world.tick = tick;
                terra.settle(&mut world, &[], &StepReport::default());
            }
            assert_eq!(world.points[0], 100 * unit_score(home));
            assert_eq!(terra.completed, 1);
            terra.start_tick(19 + delay - 1);
            assert_eq!(terra.cells[&home].progress, 100);
            terra.start_tick(19 + delay);
            assert_eq!(terra.cells[&home].progress, 90);
        }
    }

    #[test]
    fn a_lair_awards_its_version_multiplier_to_the_strongest_finisher() {
        let scenario = Scenario::generated(8, 24, 18, vec!["bot".into()], 180, false);
        for (version, multiplier) in [(Version::Early, 10), (Version::Late, 20)] {
            let mut world = World::from_scenario(&scenario);
            let mut terra = Terraform::new(&world, 8, version);
            let pos = (world.homes[0].0 + 1, world.homes[0].1);
            terra.lairs.insert(pos, 5);
            let mut plans = [Some(Plan::new(ActionKind::Disrupt, pos))];
            terra.resolve_lairs(&mut world, &mut plans, 3);
            assert_eq!(world.points[0], multiplier * 100 * unit_score(pos));
            assert_eq!(terra.lairs_destroyed, 1);
            assert_eq!(plans, [Some(Plan::hold())]);
        }
    }
}
