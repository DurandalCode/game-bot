//! Simple bots of our own (the series' black-box bots are not available here). They only use
//! the player observation and their own settlement statement.

use crate::engine::Observation;
use crate::model::{ActionKind, Kind, Plan, Pos};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Harvest,
    Sentry,
    Raider,
    Survey,
}

pub struct SimpleBot {
    pub name: String,
    pub style: Style,
    pub est_clay: i64,
    pub est_chalk: i64,
    pub est_cost: i64,
    pub max_relays: usize,
    last_service: HashMap<Pos, u32>,
    /// learnt from own statement: last observed values
    pub seen: HashMap<String, i64>,
}

impl SimpleBot {
    pub fn new(name: &str, style: Style) -> SimpleBot {
        SimpleBot { name: name.into(), style, est_clay: 5, est_chalk: 2, est_cost: 4, max_relays: 9, last_service: HashMap::new(), seen: HashMap::new() }
    }
    pub fn roster(n: usize) -> Vec<SimpleBot> {
        let styles = [Style::Harvest, Style::Sentry, Style::Raider, Style::Survey];
        (0..n).map(|i| SimpleBot::new(&format!("bot-{:02}-{}", i, format!("{:?}", styles[i % 4]).to_lowercase()), styles[i % 4])).collect()
    }

    pub fn learn(&mut self, o: &Observation) {
        // adapt estimates from two equal consecutive statements (no instant knowledge)
        for e in &o.ledger {
            let prev = self.seen.insert(e.key.clone(), e.value);
            if prev == Some(e.value) {
                match e.key.as_str() {
                    "clay_yield" => self.est_clay = e.value,
                    "chalk_yield" => self.est_chalk = e.value,
                    "link_cost" => self.est_cost = e.value,
                    _ => {}
                }
            }
        }
    }

    pub fn plan(&mut self, o: &Observation) -> Plan {
        self.learn(o);
        let y = |k: Kind| if k == Kind::Clay { self.est_clay } else { self.est_chalk };
        let reserve = match self.style { Style::Sentry => 4, _ => 0 };
        let room = o.own.len() < self.max_relays;
        if room && o.charge >= self.est_cost + reserve && !o.frontier.is_empty() {
            let home = o.home;
            let best = o.frontier.iter().max_by_key(|(p, k)| {
                let d = ((p.0 - home.0).abs() + (p.1 - home.1).abs()) as i64;
                let spread = if self.style == Style::Survey { d } else { -d };
                (y(*k) * 10 + spread, -(p.0 * 1000 + p.1))
            });
            if let Some((p, _)) = best {
                return Plan::new(ActionKind::Link, *p);
            }
        }
        if self.style == Style::Raider && o.charge >= 3 {
            let own: std::collections::HashSet<Pos> = o.own.iter().map(|x| x.0).collect();
            if let Some(t) = o.enemy.iter().find(|e| crate::model::N4.iter().any(|(dx, dy)| own.contains(&(e.0 + dx, e.1 + dy)))) {
                return Plan::new(ActionKind::Disrupt, *t);
            }
        }
        if o.charge >= 2 {
            // service the relay with the lowest hp, ties: longest since our last service
            let pick = o.own.iter().min_by_key(|(p, hp)| (*hp, self.last_service.get(p).copied().unwrap_or(0), *p));
            if let Some((p, _)) = pick {
                self.last_service.insert(*p, o.tick);
                return Plan::new(ActionKind::Service, *p);
            }
        }
        Plan::hold()
    }
}
