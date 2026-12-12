//! A scout can probe a carrier's next corridor. Only observed movement
//! confirms a crossing. Planned movement never makes a cell safe.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Escort {
    Window,
    Guide,
    Screen,
    Guard,
    Near,
}

#[derive(Default, serde::Serialize)]
pub struct GuideStats {
    pub pairs: u32,
    pub shortened: u32,
    pub probes: u32,
    pub followed: u32,
    // Includes inferred teleports, which share the same cooldown in this profile.
    pub hatch_passes: u32,
}

#[derive(Default)]
pub(super) struct Guidance {
    pub(super) mode: Option<Escort>,
    pub(super) routes: HashMap<String, Vec<P2>>,
    pub(super) stats: GuideStats,
    last_pairs: Vec<(String, String)>,
    delayed: Vec<String>,
    confirmed: Vec<(String, Vec<P2>)>,
}

impl Guidance {
    pub(super) fn uses_scouts(&self) -> bool {
        matches!(
            self.mode,
            Some(Escort::Guide | Escort::Screen | Escort::Guard | Escort::Near)
        )
    }

    pub(super) fn with_mode(mode: Option<Escort>) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
}

impl Courier2 {
    pub(super) fn expires(&self, p: P2, now: u32) -> bool {
        let until = self.cells[self.idx(p)].hatch;
        until != 0 && until <= now.saturating_add(1)
    }

    // Before observe() consumes last turn's orders, match them to the server's
    // step counts. A gap or a missing result never confirms a probe.
    pub(super) fn read_probes(&mut self, a: &Arena) {
        self.guide.routes.clear();
        if self.last.and_then(|t| t.checked_add(1)) != Some(a.turn_no) {
            self.guide.last_pairs.clear();
            self.guide.confirmed.clear();
            self.guide.delayed.clear();
            return;
        }
        let mut next = Vec::new();
        for r in &a.moves {
            let Some(path) = self.orders.get(&r.mouse_id) else {
                continue;
            };
            if r.action != "move"
                || r.requested as usize != path.len()
                || r.steps as usize > path.len()
            {
                continue;
            }
            let walked = &path[..r.steps as usize];
            if let Some((_, carrier)) = self
                .guide
                .last_pairs
                .iter()
                .find(|(scout, _)| *scout == r.mouse_id)
            {
                if !walked.is_empty() {
                    self.guide.stats.probes += 1;
                    next.push((carrier.clone(), walked.to_vec()));
                }
            }
            if self
                .guide
                .confirmed
                .iter()
                .any(|(id, steps)| *id == r.mouse_id && walked.iter().any(|p| steps.contains(p)))
            {
                self.guide.stats.followed += 1;
            }
            for &p in walked {
                if self.cells[self.idx(p)].hatch >= a.turn_no && a.turn_no > 0 {
                    self.guide.stats.hatch_passes += 1;
                }
            }
        }
        self.guide.confirmed = next;
        self.guide.last_pairs.clear();
    }

    pub(super) fn escort(&mut self, a: &Arena, cmd: &mut TeamCmd) {
        use std::{cmp::Reverse, collections::HashSet};
        let previous = std::mem::take(&mut self.guide.delayed);
        let guard = self.guide.mode == Some(Escort::Guard);
        let lateral = matches!(
            self.guide.mode,
            Some(Escort::Screen | Escort::Guard | Escort::Near)
        );
        let mut reserved = Vec::new();
        let mut taken = HashSet::new();
        let mut carriers: Vec<_> = a
            .mice
            .iter()
            .filter(|m| self.guide.routes.contains_key(&m.id))
            .collect();
        carriers.sort_by_key(|m| (Reverse(m.pocket.coins), m.hp, &m.id));
        for carrier in carriers {
            if taken.contains(&carrier.id) || previous.contains(&carrier.id) {
                continue;
            }
            if guard && carrier.hp > 50 && carrier.pocket.coins < 4 {
                continue;
            }
            let Some(base) = self.orders.get(&carrier.id) else {
                continue;
            };
            let route = &self.guide.routes[&carrier.id];
            let fresh = |p: &P2| {
                let c = self.cells[self.idx(*p)];
                !c.crossed && c.hatch == 0
            };
            let Some(first) = base.iter().position(fresh) else {
                continue;
            };
            // A probe costs time. Keep a margin even if the remaining path
            // were a straight run at full speed.
            let d = carrier.position[0].abs_diff(self.center()[0])
                + carrier.position[1].abs_diff(self.center()[1]);
            if self.supply_remaining <= d.div_ceil(carrier.speed.max(1)) + 6 {
                continue;
            }
            let mut best = None;
            for scout in &a.mice {
                if scout.pocket.coins >= carrier.pocket.coins
                    || taken.contains(&scout.id)
                    || !self.orders.contains_key(&scout.id)
                    || scout.speed == 0
                {
                    continue;
                }
                let on_path = route.iter().position(|&p| p == scout.position);
                let from = if let Some(i) = on_path {
                    i + 1
                } else if lateral {
                    let Some(i) = route.iter().take(first + 1).position(|p| {
                        p[0].abs_diff(scout.position[0]) + p[1].abs_diff(scout.position[1]) == 1
                    }) else {
                        continue;
                    };
                    i
                } else {
                    continue;
                };
                if from > first {
                    continue;
                }
                let mut probe: Vec<_> = route[from..]
                    .iter()
                    .take(scout.speed as usize)
                    .copied()
                    .collect();
                // Do not occupy a reserved endpoint, leave the scout on a
                // rearming trap, or divert it to collect the carrier's load.
                if let Some(i) = probe.iter().position(|&p| p == self.center()) {
                    probe.truncate(i);
                }
                self.balls.limit(scout, &mut probe);
                while probe.last().is_some_and(|&p| {
                    let c = self.cells[self.idx(p)];
                    (c.busy && !self.orders[&scout.id].ends_with(&[p]))
                        || c.loot & (BAG | COIN) != 0
                        || self.balls.unsafe_end(scout, p)
                        || self.expires(p, a.turn_no)
                }) {
                    probe.pop();
                }
                let count = probe.iter().filter(|p| fresh(p)).count();
                if count == 0 {
                    continue;
                }
                let score = (
                    count,
                    scout.equipment.cap,
                    Reverse(scout.pocket.coins),
                    scout.hp,
                );
                if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best = Some((score, scout, probe));
                }
            }
            let Some((_, scout, probe)) = best else {
                continue;
            };
            let mut follow = base[..first].to_vec();
            while follow.last().is_some_and(|&p| {
                self.cells[self.idx(p)].busy
                    || self.balls.unsafe_end(carrier, p)
                    || self.expires(p, a.turn_no)
            }) {
                follow.pop();
            }
            if guard && carrier.hp > 50 && base.len() - follow.len() > 2 {
                continue;
            }
            // Never replace a safe departure by waiting on a known danger.
            if follow.is_empty() {
                let c = self.cells[self.idx(carrier.position)];
                if c.busy
                    || c.lane == a.turn_no.saturating_add(1)
                    || self.balls.incoming(carrier.position)
                    || self.balls.unsafe_end(carrier, carrier.position)
                    || self.expires(carrier.position, a.turn_no)
                {
                    continue;
                }
            }
            self.guide.stats.pairs += 1;
            self.guide.stats.shortened += (base.len() - follow.len()) as u32;
            self.guide
                .last_pairs
                .push((scout.id.clone(), carrier.id.clone()));
            self.guide.delayed.push(carrier.id.clone());
            // Reservations from the original pass stay conservative. Newly
            // chosen endpoints are released together after all assignments.
            for (m, path) in [(carrier, follow), (scout, probe)] {
                taken.insert(&m.id);
                let end = path.last().copied().unwrap_or(m.position);
                let index = self.idx(end);
                self.cells[index].busy = true;
                reserved.push(index);
                if path.is_empty() {
                    cmd.mice.retain(|c| c.id != m.id);
                    self.orders.remove(&m.id);
                } else {
                    cmd.mice.iter_mut().find(|c| c.id == m.id).unwrap().path = Some(path.clone());
                    self.orders.insert(m.id.clone(), path);
                }
            }
        }
        for i in reserved {
            self.cells[i].busy = false;
        }
    }
}
