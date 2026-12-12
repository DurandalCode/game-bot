//! Compact, in-process matches for comparing score policies in large Canals lobbies.
use canals_engine::bots::{SimpleBot, Style};
use canals_engine::engine::{Engine, Observation};
use canals_engine::model::{ActionKind, Kind, Plan, Pos};
use canals_engine::rules::{CanalsParams, CanalsRules};
use canals_engine::scenario::Scenario;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead};
use std::time::Instant;

#[path = "canals-league/terra.rs"]
mod terra;
use terra::{Goal, Terraform, Version};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Profile {
    Harvest,
    Sentry,
    Raider,
    Survey,
    Clay,
    Chalk2,
    Chalk4,
    Chalk6,
    Chalk8,
    Adaptive,
    ClayRaid,
    ChalkRaid,
    Terraform,
    Bonus,
    Network,
    TerraformRaid,
    Lair,
    LairRaid,
}

impl Profile {
    fn goal(self) -> Option<Goal> {
        Some(match self {
            Self::Terraform => Goal::Expand,
            Self::Bonus => Goal::Bonus,
            Self::Network => Goal::Network,
            Self::TerraformRaid => Goal::Raid,
            Self::Lair => Goal::Lair,
            Self::LairRaid => Goal::LairRaid,
            _ => return None,
        })
    }
}

enum Bot {
    Simple(SimpleBot),
    Score {
        target_chalk: Option<usize>,
        aggressive: bool,
        enemy_focus: Option<Pos>,
        known_land: HashMap<Pos, Kind>,
        estimates: SimpleBot,
    },
}

impl Bot {
    fn new(name: &str, profile: Profile, params: &CanalsParams) -> Self {
        let simple = |style| {
            let mut bot = SimpleBot::new(name, style);
            bot.max_relays = params.relay_cap;
            bot
        };
        use Profile::*;
        match profile {
            Harvest => Self::Simple(simple(Style::Harvest)),
            Sentry => Self::Simple(simple(Style::Sentry)),
            Raider => Self::Simple(simple(Style::Raider)),
            Survey => Self::Simple(simple(Style::Survey)),
            _ => Self::Score {
                target_chalk: match profile {
                    Clay | ClayRaid => Some(0),
                    Chalk2 => Some(2),
                    Chalk4 => Some(4),
                    Chalk6 => Some(6),
                    Chalk8 | ChalkRaid => Some(8),
                    _ => None,
                },
                aggressive: matches!(profile, ClayRaid | ChalkRaid),
                enemy_focus: None,
                known_land: HashMap::new(),
                estimates: simple(Style::Harvest),
            },
        }
    }

    fn plan(&mut self, o: &Observation, params: &CanalsParams) -> Plan {
        match self {
            Self::Simple(bot) => bot.plan(o),
            Self::Score {
                target_chalk,
                aggressive,
                enemy_focus,
                known_land,
                estimates,
            } => {
                estimates.learn(o);
                known_land.extend(o.frontier.iter().copied());
                let chalk = o
                    .own
                    .iter()
                    .filter(|(p, _)| known_land.get(p) == Some(&Kind::Chalk))
                    .count();
                let maintenance = o
                    .own
                    .iter()
                    .filter(|(p, hp)| *p != o.home && *hp <= params.durability.damage)
                    .min_by_key(|(p, hp)| (*hp, *p));
                if o.charge >= params.service_cost {
                    if let Some((at, _)) = maintenance {
                        return Plan::new(ActionKind::Service, *at);
                    }
                }
                let can_build = o.charge >= estimates.est_cost && o.own.len() < params.relay_cap;
                let attack = if o.charge >= params.disrupt_cost {
                    enemy_focus
                        .filter(|p| o.enemy.binary_search(p).is_ok())
                        .or_else(|| {
                            o.enemy
                                .iter()
                                .min_by_key(|p| (distance(**p, o.home), **p))
                                .copied()
                        })
                } else {
                    None
                };
                if *aggressive || !can_build {
                    if let Some(at) = attack {
                        *enemy_focus = Some(at);
                        return Plan::new(ActionKind::Disrupt, at);
                    }
                }
                if can_build {
                    let prefer_chalk = target_chalk
                        .map_or(estimates.est_chalk > estimates.est_clay, |target| {
                            chalk < target.min(params.relay_cap.saturating_sub(1))
                        });
                    if let Some((at, _)) = o.frontier.iter().min_by_key(|(p, kind)| {
                        let undesired = (*kind == Kind::Chalk) != prefer_chalk;
                        (undesired, distance(*p, o.home), *p)
                    }) {
                        return Plan::new(ActionKind::Link, *at);
                    }
                }
                if let Some(at) = attack {
                    *enemy_focus = Some(at);
                    return Plan::new(ActionKind::Disrupt, at);
                }
                Plan::hold()
            }
        }
    }
}

fn distance(a: Pos, b: Pos) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

#[derive(Deserialize)]
struct Match {
    seed: u64,
    width: i32,
    height: i32,
    turns: u32,
    shifts: bool,
    schedule: Option<BTreeMap<u32, BTreeMap<String, i64>>>,
    terraform: Option<Version>,
    params: CanalsParams,
    profiles: Vec<Profile>,
}

fn run(mut input: Match) -> Result<Value, &'static str> {
    let n = input.profiles.len();
    let names = (0..n).map(|i| format!("bot-{i:03}")).collect::<Vec<_>>();
    let mut scenario = Scenario::generated(
        input.seed,
        input.width,
        input.height,
        names,
        input.turns,
        input.shifts,
    );
    if scenario.homes.iter().collect::<HashSet<_>>().len() != n {
        return Err("home cells must be distinct");
    }
    if let Some(schedule) = input.schedule {
        if schedule.keys().any(|tick| *tick >= input.turns) {
            return Err("rule changes must take effect before the end of the match");
        }
        scenario.schedule = schedule;
    }
    if input.terraform.is_some() {
        scenario.schedule.clear();
        scenario.initial_rules.clay_yield = 0;
        scenario.initial_rules.chalk_yield = 0;
        input.params.relay_cap = 30;
        input.params.durability.hp_base = 50;
        input.params.durability.hp_per_a = 0;
        input.params.durability.cap_base = 50;
        input.params.durability.cap_per_a = 0;
        input.params.durability.heal = 5;
        input.params.durability.damage = 5;
    }
    scenario.params = input.params.clone();
    let mut bots: Vec<_> = scenario
        .players
        .iter()
        .zip(&input.profiles)
        .map(|(name, profile)| Bot::new(name, *profile, &input.params))
        .collect();
    let mut engine = Engine::new(
        scenario,
        Box::new(CanalsRules {
            p: input.params.clone(),
        }),
        "logical",
    );
    let mut terra = input
        .terraform
        .map(|version| Terraform::new(&engine.world, input.seed, version));
    let started = Instant::now();
    let (mut contested, mut refused, mut invalid, mut disrupts, mut deaths) = (0, 0, 0, 0, 0);
    let mut tick_ms = Vec::new();
    while !engine.finished() {
        let tick_started = Instant::now();
        if let Some(terra) = &mut terra {
            terra.start_tick(engine.world.tick);
        }
        let mut plans = engine
            .observe_local_bots()
            .into_iter()
            .zip(bots.iter_mut().zip(&input.profiles))
            .map(|(mut o, (bot, profile))| {
                if let Some(terra) = &terra {
                    terra.prepare_observation(&mut o);
                    if let Some(goal) = profile.goal() {
                        return Some(terra.plan(&o, goal, &input.params));
                    }
                }
                Some(bot.plan(&o, &input.params))
            })
            .collect::<Vec<_>>();
        disrupts += plans
            .iter()
            .flatten()
            .filter(|p| p.action == ActionKind::Disrupt)
            .count();
        if let Some(terra) = &mut terra {
            terra.resolve_lairs(&mut engine.world, &mut plans, input.params.disrupt_cost);
        }
        let settlement = engine.step_unlogged(&plans);
        if let Some(terra) = &mut terra {
            terra.settle(&mut engine.world, &plans, &settlement);
        }
        contested += settlement.contested.len();
        refused += settlement.refused.len();
        invalid += settlement.invalid.len();
        deaths += settlement.deaths.len();
        tick_ms.push(tick_started.elapsed().as_secs_f64() * 1000.0);
    }
    tick_ms.sort_unstable_by(f64::total_cmp);
    Ok(json!({
        "seed": input.seed, "size": [input.width, input.height], "turns": engine.world.tick,
        "shifts": !engine.scenario.schedule.is_empty(), "schedule": engine.scenario.schedule,
        "points": engine.world.points,
        "homes": engine.world.homes, "relays": engine.world.relay_counts(),
        "contested": contested, "refused": refused, "invalid": invalid,
        "disrupts": disrupts, "relay_deaths": deaths,
        "terraform_completed": terra.as_ref().map(|t| t.completed),
        "lairs_destroyed": terra.as_ref().map(|t| t.lairs_destroyed),
        "seconds": started.elapsed().as_secs_f64(),
        "tick_ms_p95": tick_ms.get((tick_ms.len() * 95).div_ceil(100).saturating_sub(1)),
    }))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for line in io::stdin().lock().lines() {
        println!("{}", run(serde_json::from_str(&line?)?)?);
    }
    Ok(())
}
