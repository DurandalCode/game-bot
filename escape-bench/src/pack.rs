//! Local patrol and recall, usable without privileged map information.
use crate::{
    api::{Arena, MouseCmd, P2},
    customs_v2::Watch,
    engine::TeamCmd,
    hunt::engage_on,
    model::Dir,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub struct Patrol {
    round: Option<String>,
    visited: HashMap<P2, u32>,
    anchor: Option<P2>,
    spawn: HashSet<P2>,
    previous: Option<(u32, Vec<MouseCmd>)>,
    // Temporary congestion must not permanently cut off a corridor.
    yield_cell: HashMap<String, (P2, u32)>,
}

impl Patrol {
    fn observe(&mut self, a: &Arena) {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Default::default()
            };
        }
        self.yield_cell.retain(|_, (_, until)| *until >= a.turn_no);
        let Some((turn, orders)) = self.previous.take() else {
            return;
        };
        if turn.checked_add(1) != Some(a.turn_no) {
            return;
        }
        for r in &a.moves {
            if !matches!(r.reason.as_str(), "spawn" | "collision") {
                continue;
            }
            let Some(cmd) = orders.iter().find(|c| c.id == r.mouse_id) else {
                continue;
            };
            let Some(path) = cmd.path.as_ref() else {
                continue;
            };
            // The final dash coordinate is the target, not a step taken by us.
            let dash = cmd.target.is_some();
            if r.action != (if dash { "dash" } else { "move" })
                || r.requested as usize + usize::from(dash) != path.len()
                || r.steps >= r.requested
            {
                continue;
            }
            let i = r.steps as usize;
            if i > 0 && path[i - 1] != r.position {
                continue;
            }
            if r.reason == "spawn" {
                self.spawn.insert(path[i]);
            } else if i == 0 {
                self.yield_cell
                    .insert(cmd.id.clone(), (path[0], a.turn_no + 1));
            }
        }
    }

    pub fn patrol(&mut self, a: &Arena, roam: bool) -> TeamCmd {
        self.plan(a, roam, false, false, None)
    }

    pub fn decide(&mut self, a: &Arena, _remaining: u32) -> TeamCmd {
        self.plan(a, false, true, true, None)
    }

    /// Use the shared perimeter when the arena reports a square field.
    /// Without reliable dimensions retain Pack navigation and its memory.
    pub fn ring(&mut self, a: &Arena, size: Option<[i32; 2]>) -> TeamCmd {
        self.plan(a, false, true, true, Self::band(size))
    }

    pub(crate) fn checkpoint(
        &mut self,
        a: &Arena,
        size: Option<P2>,
        watch: &mut Watch,
        recall: bool,
    ) -> TeamCmd {
        match Self::band(size) {
            Some(band) => self.plan_inner(a, false, true, recall, Some(band), Some(watch)),
            None => self.plan(a, false, true, recall, None),
        }
    }

    fn band(size: Option<P2>) -> Option<(P2, i32)> {
        size.filter(|[w, h]| w == h && *w > 36)
            .map(|[side, _]| ([side / 2; 2], side / 2 - 18))
    }

    pub(crate) fn remember_orders(&mut self, turn: u32, cmd: &TeamCmd) {
        self.previous = Some((turn, cmd.mice.clone()));
    }

    pub(crate) fn plan(
        &mut self,
        a: &Arena,
        roam: bool,
        fight: bool,
        recall: bool,
        ring: Option<(P2, i32)>,
    ) -> TeamCmd {
        self.plan_inner(a, roam, fight, recall, ring, None)
    }

    fn plan_inner(
        &mut self,
        a: &Arena,
        roam: bool,
        fight: bool,
        recall: bool,
        ring: Option<(P2, i32)>,
        mut watch: Option<&mut Watch>,
    ) -> TeamCmd {
        self.observe(a);
        let mut c = TeamCmd::default();
        let Some(first) = a.mice.first() else {
            // The next squad may start inside a previously blocked room.
            self.spawn.clear();
            self.anchor = None;
            self.yield_cell.clear();
            return c;
        };
        let [x, y] = *self.anchor.get_or_insert(first.position);
        let cells: HashSet<_> = a
            .cells
            .iter()
            .copied()
            .filter(|q| !self.spawn.contains(q))
            .collect();
        let experiment = watch.as_deref().map(|w| w.opts24).unwrap_or_default();
        let next = watch.as_deref().map(|w| w.opts27).unwrap_or_default();
        let trial = watch.as_deref().map(|w| w.opts26).unwrap_or_default();
        let close = watch.as_deref().is_some_and(|w| w.close25);
        let opts = watch.as_deref().map(|w| w.opts23).unwrap_or_default();
        let tactics = watch.as_deref().map(|w| w.tactics).unwrap_or_default();
        let genes = watch.as_deref().map(|w| w.genes).unwrap_or_default();
        if fight {
            if let Some((w, (center, radius))) = watch
                .as_deref_mut()
                .zip(ring)
                .filter(|(w, _)| w.variant.upgraded())
            {
                let extra = w.floor.extend_ring(
                    a.turn_no,
                    center,
                    radius,
                    &cells,
                    &self.spawn,
                    genes.floor_turns,
                );
                let mut combat = genes;
                if !w.variant.guard() {
                    combat.risk_percent = 0;
                }
                if experiment.finish {
                    crate::customs_finish24::engage(a, &mut c, &cells, &extra, &combat, trial.pressure, next);
                } else {
                    crate::hunt::engage_timed(
                        a, &mut c, false, &cells, Some(&extra), Some(&combat), opts.tempo,
                    );
                }
            } else {
                engage_on(a, &mut c, false, &cells);
            }
            if recall && regroup(a, &c) {
                let delay = next.delay && crate::customs_v27::can_wait(a)
                    && watch.as_deref().is_some_and(|w| w.waited.and_then(|t| t.checked_add(1)) != Some(a.turn_no));
                if !delay {
                    return TeamCmd {
                        recall: true,
                        ..Default::default()
                    };
                }
                if let Some(w) = watch.as_deref_mut() {
                    w.waited = Some(a.turn_no);
                }
            }
        }
        // Project our own orders for positioning only. Occupancy, threats and
        // all future attacks still use the real observations.
        let forecast = (trial.forecast && !c.mice.is_empty())
            .then(|| crate::customs_follow26::forecast(a, &c));
        let targets = forecast.as_deref().unwrap_or(&a.enemy);
        let assignments = watch
            .as_deref_mut()
            .zip(ring)
            .map(|(w, (center, radius))| w.assign(a, &c, center, radius))
            .unwrap_or_default();
        let mut busy: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
        // Dashes finish before normal moves. Reserve their landings first.
        for cmd in &c.mice {
            if let Some([.., landing, _]) = cmd.path.as_deref() {
                busy.insert(*landing);
            }
        }
        for m in &a.mice {
            self.visited.insert(m.position, a.turn_no + 1);
            if c.mice.iter().any(|cmd| cmd.id == m.id) {
                continue;
            }
            if experiment.pivot {
                let turn = crate::customs_v24::pivot(a, m, &cells, &busy).or_else(|| {
                    if trial.pivot {
                        crate::customs_pivot26::pivot(a, m, &cells, &busy)
                    } else {
                        None
                    }
                });
                if let Some(dir) = turn {
                    c.mice.push(MouseCmd {
                        id: m.id.clone(),
                        facing: Some(dir.name().into()),
                        ..Default::default()
                    });
                    continue;
                }
            }
            let assigned = assignments.get(&m.id).copied();
            let sweep = ring.filter(|_| trial.sweep && assigned.is_none())
                .and_then(|(center, radius)| crate::customs_sweep26::sweep(a, m, center, radius))
                .map(|s| if next.turn_back { s.towards_contacts(a, m) } else { s })
                .map(|s| if next.scout { s.towards_scout(a, m) } else { s });
            let rally = if next.rally && sweep.is_some() {
                crate::customs_v27::rally(a, m)
            } else {
                None
            };
            let aim = watch.as_deref().filter(|_| sweep.is_none())
                .and_then(|w| w.aim(m, a.turn_no, assigned));
            let approach = opts.approach && m.dash_cooldown <= 1 && !assignments.contains_key(&m.id);
            let evade = ((opts.recover && m.dash_cooldown > 1 && m.hp <= 70)
                || m.hp <= genes.evade_hp as i32 || (tactics.evade && m.immunity_turns == 0))
                && m.dash_cooldown > 0
                && watch.as_deref().is_some_and(|w| w.variant.upgraded());
            let avoid = self.yield_cell.get(&m.id).map(|v| v.0);
            let allies = (trial.support && m.immunity_turns <= 1 && !a.enemy.is_empty())
                .then(|| crate::customs_v26::anchors(a, m, &c));
            let angles = trial.angles && m.dash_cooldown <= 1 && !a.enemy.is_empty();
            let mut todo = VecDeque::from([(m.position, 0, m.position)]);
            let mut parent = HashMap::from([(m.position, (m.position, 0))]);
            let mut best = (0, m.position);
            let mut last_from = m.position;
            while let Some((q, d, prev)) = todo.pop_front() {
                if !busy.contains(&q) {
                    let age = (a.turn_no + 2 - self.visited.get(&q).copied().unwrap_or(0)).min(30);
                    let span = q[0].abs_diff(x).max(q[1].abs_diff(y));
                    let penalty = if let Some(([cx, cy], radius)) = ring {
                        let distance =
                            ((q[0] - cx) as f64).hypot((q[1] - cy) as f64).round() as i32;
                        distance.abs_diff(radius).saturating_sub(genes.ring_slack)
                            * genes.ring_penalty
                    } else if roam {
                        0
                    } else {
                        span.saturating_sub(18) * 20
                    };
                    let bonus = aim.map_or(0, |goal| {
                        goal.bonus(q, prev, &genes)
                            + if tactics.support && m.dash_cooldown <= 1 {
                                goal.setup(q, prev, &cells, &busy)
                            } else {
                                0
                            }
                    });
                    let bonus = if approach {
                        bonus + crate::customs_v23::approach(a, q, prev, &cells, &busy)
                    } else {
                        bonus
                    };
                    let penalty = penalty
                        + if evade {
                            crate::customs_v21::exposure(&a.enemy, m.hp, q, prev)
                        } else {
                            0
                        };
                    // A change of approach can add two steps without advancing.
                    // Neutral scoring gives all routes to q its shortest distance.
                    let progress = if trial.neutral { parent[&q].1 } else { d };
                    let mut score = (10000 + age * 8 + progress + bonus).saturating_sub(penalty);
                    if experiment.cover {
                        score = score.saturating_add_signed(crate::customs_survival24::bonus(
                            a, m, q, prev, &cells, &busy, trial.evade, next.guard,
                        ));
                    }
                    if experiment.flank && m.dash_cooldown <= 1 {
                        score += crate::customs_v24::flank(targets, q, prev, &cells, &busy);
                    }
                    if close && (m.dash_cooldown <= 1 || (next.advance && m.dash_cooldown == 2)) {
                        let value = crate::customs_v25::contact(targets, m, q, prev, &cells, &busy, next.multiple);
                        score += if m.dash_cooldown == 2 { value / 2 } else { value };
                    }
                    if let Some(goal) = rally {
                        score = score.saturating_add_signed(crate::customs_v27::progress(m.position,q,goal));
                    } else if let Some(sweep) = &sweep {
                        score += sweep.bonus(q);
                    }
                    if let Some(allies) = &allies {
                        score += crate::customs_v26::support(q, allies, m);
                    }
                    if (score, q) > best {
                        best = (score, q);
                        last_from = prev;
                    }
                }
                // Only expand the canonical path. A different final step
                // changes facing, but never the reachable set.
                if d >= m.speed || (angles && parent[&q].0 != prev) {
                    continue;
                }
                for dir in Dir::ALL {
                    let (dx, dy) = dir.delta();
                    let n = [q[0] + dx, q[1] + dy];
                    if d == 0 && Some(n) == avoid {
                        continue;
                    }
                    if !cells.contains(&n) {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(slot) = parent.entry(n) {
                        slot.insert((q, d + 1));
                        todo.push_back((n, d + 1, q));
                    } else if angles && !busy.contains(&n) && Some(n) != avoid {
                        // A final A-B-A turn is legal. Avoid known traps and
                        // occupied cells for the extra step through B.
                        if n != prev || (trial.reverse && !busy.contains(&q)
                            && !a.traps.iter().any(|trap| trap.position == q || trap.position == n))
                        {
                            todo.push_back((n, d + 1, q));
                        }
                    }
                }
            }
            let mut q = best.1;
            if q == m.position {
                let facing = Dir::parse(&m.facing).unwrap_or(Dir::Up).opposite();
                c.mice.push(MouseCmd {
                    id: m.id.clone(),
                    facing: Some(facing.name().into()),
                    ..Default::default()
                });
                continue;
            }
            busy.insert(q);
            let mut path = vec![q];
            q = last_from;
            while q != m.position {
                path.push(q);
                q = parent[&q].0;
            }
            path.reverse();
            c.mice.push(MouseCmd {
                id: m.id.clone(),
                path: Some(path),
                ..Default::default()
            });
        }
        self.remember_orders(a.turn_no, &c);
        c
    }
}

// The test server rejects exactly three active mice, even with HTTP 200.
pub fn regroup(a: &Arena, c: &TeamCmd) -> bool {
    (1..3).contains(&a.mice.len()) && !c.mice.iter().any(|m| m.target.is_some())
}
