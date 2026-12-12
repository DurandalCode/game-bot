use super::*;
use crate::{distance, Kind, OptionPath};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub(super) struct Draft {
    pub action: Action,
}
#[derive(Clone, Copy)]
struct Node {
    prev: Pos,
    ticks: i32,
    hazard: u32,
    hatch_hits: i32,
    // Turn of activation on arrival, if this path itself triggered the hatch.
    // The global trap record remains unchanged until actual server evidence.
    triggered: Option<i32>,
}
type Tree = HashMap<Pos, Node>;
type View = Vec<(Pos, f64)>;
fn turns(ticks: i32, s: i32) -> i32 {
    ticks / s + i32::from(ticks % s != 0)
}
fn path(tree: &Tree, mut p: Pos) -> Vec<Pos> {
    let mut v = vec![];
    while tree[&p].prev != p {
        v.push(p);
        p = tree[&p].prev;
    }
    v.reverse();
    v
}
fn kind(r: Resource) -> Kind {
    match r {
        Resource::Coins => Kind::Coins,
        Resource::Cheese => Kind::Cheese,
        Resource::Boots => Kind::Boots,
        Resource::Belt => Kind::Belt,
        Resource::Armor => Kind::Armor,
        Resource::Cap => Kind::Cap,
    }
}
struct Threats {
    balls: [HashMap<Pos, f64>; 2],
    enemies: HashMap<Pos, f64>,
    occupied: HashSet<Pos>,
}
impl Threats {
    fn new(w: &WorldModel) -> Self {
        let mut s = Self {
            balls: Default::default(),
            enemies: HashMap::new(),
            occupied: w.mice.iter().map(|a| a.mouse.pos).collect(),
        };
        for f in w.enemies.values().filter(|f| f.age(w.now) <= 3) {
            let p = f.value.pos;
            if f.turn == w.now {
                s.occupied.insert(p);
            }
            for dx in -2..=2 {
                for dy in -2..=2 {
                    let q = (p.0.saturating_add(dx), p.1.saturating_add(dy));
                    let d = distance(p, q);
                    if d <= 2 {
                        let e = s.enemies.entry(q).or_default();
                        *e = e.max(f.confidence(w.now) * 0.10 / (1 + d) as f64);
                    }
                }
            }
        }
        // Branch at an unobserved barrier. At most two forecast turns and one
        // stale turn. Intersect the entire swept set, including starting cells.
        for f in w.balls.values().filter(|f| f.age(w.now) <= 1) {
            let mut states = BTreeSet::new();
            for d in Dir::ALL {
                if f.value.direction.is_none_or(|v| v == d) {
                    states.insert((f.value.pos, d));
                }
            }
            for offset in 0..(2 + f.age(w.now)) {
                let t = offset - f.age(w.now);
                let mut swept: BTreeSet<_> = states.iter().map(|v| v.0).collect();
                for _ in 0..4 {
                    let mut next = BTreeSet::new();
                    for &(p, d) in &states {
                        let front = d.step(p);
                        let geo = front.map_or(Terrain::Wall, |q| w.terrain(q));
                        if geo != Terrain::Wall {
                            next.insert((front.unwrap(), d));
                        }
                        if matches!(geo, Terrain::Unknown | Terrain::Wall) {
                            let back = d.opposite();
                            if let Some(q) = back.step(p).filter(|q| w.terrain(*q) != Terrain::Wall)
                            {
                                next.insert((q, back));
                                if w.terrain(q) == Terrain::Unknown {
                                    next.insert((p, d));
                                }
                            } else {
                                next.insert((p, d));
                            }
                        }
                    }
                    states = next;
                    swept.extend(states.iter().map(|v| v.0));
                }
                if t >= 0 {
                    let weight = f.confidence(w.now) / (1. + offset as f64 * 0.4);
                    for p in swept {
                        let e = s.balls[t as usize].entry(p).or_default();
                        *e = e.max(weight);
                    }
                }
            }
        }
        s
    }
    fn exposure(&self, p: Pos, a: &Ally, t: i32) -> u32 {
        let ball = self
            .balls
            .get(t as usize)
            .and_then(|b| b.get(&p))
            .copied()
            .unwrap_or(0.);
        let enemy = self.enemies.get(&p).copied().unwrap_or(0.) / (1. + f64::from(t));
        ((ball * if a.mouse.hp <= 75 { 1.8 } else { 0.42 }
            + enemy * if a.mouse.armor { 0.4 } else { 1. })
            * 1000.) as u32
    }
}
impl WorldModel {
    // Primary label is arrival time. Among equal arrivals prefer lower
    // cumulative exposure. No assumed shortcut across fog. Hatch activation
    // consumes the rest of the movement turn. Exit is a terminal node.
    fn tree(&self, a: &Ally, th: &Threats, dash: bool) -> Tree {
        let start = a.mouse.pos;
        let speed = a.mouse.speed();
        let mut result = Tree::new();
        let initial = th.exposure(start, a, 0)
            + if self.trap_active(start, self.now) {
                700
            } else {
                0
            };
        result.insert(
            start,
            Node {
                prev: start,
                ticks: 0,
                hazard: initial,
                hatch_hits: 0,
                triggered: None,
            },
        );
        let mut queue = BinaryHeap::from([Reverse((0, initial, start))]);
        while let Some(Reverse((ticks, h, p))) = queue.pop() {
            let old = result[&p];
            if (ticks, h) != (old.ticks, old.hazard) {
                continue;
            }
            if self.exit == Some(p) && p != start {
                continue;
            }
            let phase = if dash { 0 } else { ticks / speed };
            let at = self.now.saturating_add(phase);
            // Standing on a rearming trap interrupts the next movement phase.
            // Keep the arrival option, but do not forecast travel beyond it.
            if ticks % speed == 0
                && self.trap_active(p, at)
                && old.triggered.is_none_or(|t| at.saturating_sub(t) >= 6)
            {
                continue;
            }
            if dash && ticks >= 11 + i32::from(a.mouse.boots) * 2 {
                continue;
            }
            for d in Dir::ALL {
                let Some(q) = d.step(p) else { continue };
                if !self.edge(p, q) {
                    continue;
                }
                let active = self.trap_active(q, self.now.saturating_add(phase));
                if active && (dash || self.traps[&q].value == Stationary::Teleport) {
                    continue;
                }
                let hits = old.hatch_hits + i32::from(active);
                if 50 * (hits - i32::from(a.mouse.cap)).max(0) >= a.mouse.hp {
                    continue;
                }
                let next = if active {
                    (phase + 1) * speed
                } else {
                    ticks + 1
                };
                let age = self.tiles[&q].age(self.now).min(100) as u32;
                let risk = h.saturating_add(
                    th.exposure(q, a, phase)
                        + 2
                        + age / 8
                        + if active {
                            if a.mouse.cap && hits == 1 {
                                150
                            } else {
                                650
                            }
                        } else {
                            0
                        },
                );
                if result
                    .get(&q)
                    .is_none_or(|v| (next, risk) < (v.ticks, v.hazard))
                {
                    result.insert(
                        q,
                        Node {
                            prev: p,
                            ticks: next,
                            hazard: risk,
                            hatch_hits: hits,
                            triggered: active.then_some(at),
                        },
                    );
                    queue.push(Reverse((next, risk, q)));
                }
            }
        }
        result
    }
    // Reverse directed graph. A known teleport is excluded from a long-range
    // return prediction. A hatch gets one conservative stop allowance.
    fn return_tree(&self, s: i32) -> HashMap<Pos, (i32, bool)> {
        let mut out = HashMap::new();
        let Some(exit) = self.exit else { return out };
        let mut queue = BinaryHeap::from([Reverse((0, false, exit))]);
        out.insert(exit, (0, false));
        while let Some(Reverse((ticks, uncertain, p))) = queue.pop() {
            if out[&p] != (ticks, uncertain) {
                continue;
            }
            if self
                .trap(p)
                .is_some_and(|f| f.value == Stationary::Teleport)
            {
                continue;
            }
            let extra = if self.trap(p).is_some() { s - 1 } else { 0 };
            for d in Dir::ALL {
                let Some(q) = d.step(p) else { continue };
                if matches!(self.terrain(q), Terrain::Unknown | Terrain::Wall) || !self.edge(q, p) {
                    continue;
                }
                let next = (ticks + 1 + extra, uncertain || self.trap(p).is_some());
                if out.get(&q).is_none_or(|v| next < *v) {
                    out.insert(q, next);
                    queue.push(Reverse((next.0, next.1, q)));
                }
            }
        }
        out
    }
    fn scout_view(&self, p: Pos, dir: Dir, th: &Threats) -> View {
        // Local sample of a 180 degree sector. Four-cell lookahead and opacity
        // discounts are estimator parameters, not limits on server vision.
        let (fx, fy) = dir.delta();
        let projected = dir.step(p).filter(|q| {
            self.edge(p, *q)
                && Dir::ALL.iter().any(|side| {
                    let (x, y) = side.delta();
                    x * fx + y * fy == 0
                        && side
                            .step(p)
                            .is_some_and(|v| self.terrain(v) == Terrain::Wall)
                        && side
                            .step(*q)
                            .is_some_and(|v| self.terrain(v) == Terrain::Wall)
                })
                && !th.occupied.contains(q)
        });
        let mut out = BTreeMap::<Pos, f64>::new();
        for origin in std::iter::once(p).chain(projected) {
            for dx in -4i32..=4 {
                for dy in -4i32..=4 {
                    let n = dx.abs().max(dy.abs());
                    if n == 0 || dx * fx + dy * fy < 0 || dx * dx + dy * dy > 16 {
                        continue;
                    }
                    let mut weight = 1.;
                    for i in 1..=n {
                        let Some(x) = origin
                            .0
                            .checked_add((dx as f64 * i as f64 / n as f64).round() as i32)
                        else {
                            break;
                        };
                        let Some(y) = origin
                            .1
                            .checked_add((dy as f64 * i as f64 / n as f64).round() as i32)
                        else {
                            break;
                        };
                        let q = (x, y);
                        if th.occupied.contains(&q) || self.terrain(q) == Terrain::Wall {
                            break;
                        }
                        if self.terrain(q) == Terrain::Unknown {
                            if i == n {
                                let e = out.entry(q).or_default();
                                *e = e.max(weight);
                            }
                            weight *= 0.58;
                        }
                    }
                }
            }
        }
        out.into_iter().collect()
    }
    fn ring_bonus(&self, p: Pos, start: Pos, hint: Option<((f64, f64), f64)>) -> f64 {
        let Some((c, r)) = hint else { return 1. };
        let (x, y) = (f64::from(p.0) - c.0, f64::from(p.1) - c.1);
        let d = x.hypot(y);
        let old = (f64::from(start.0) - c.0).hypot(f64::from(start.1) - c.1);
        let near_ring = ((d / r - 1.).abs().min((d / r - 0.5).abs()) / 0.18).min(1.);
        let tangent = Dir::ALL.iter().any(|dir| {
            let (u, v) = dir.delta();
            (x * f64::from(u) + y * f64::from(v)).abs() < d * 0.65
                && dir.step(p).is_some_and(|q| self.edge(p, q))
        });
        1. + 0.12 * ((old - d) / r).clamp(-1., 1.)
            + if tangent { 0.06 * (1. - near_ring) } else { 0. }
    }
}

impl WorldModel {
    fn walk(&self, a: &Ally, t: &Tree, p: Pos, look: Option<Dir>) -> Action {
        if p == a.mouse.pos {
            return look
                .filter(|d| *d != a.facing)
                .map_or(Action::Wait, Action::Turn);
        }
        let mut v = path(t, p);
        v.truncate(a.mouse.speed() as usize);
        if let Some(i) = v.iter().position(|q| self.trap_active(*q, self.now)) {
            v.truncate(i + 1)
        }
        Action::Move(v)
    }
    pub(super) fn options(&self) -> (State, Vec<OptionDetail>, Vec<Draft>) {
        let mut state = State {
            turn: self.now,
            remaining: self.remaining,
            score: self.score,
            mice: self.mice.iter().map(|a| a.mouse.clone()).collect(),
            options: vec![],
        };
        let (mut details, mut drafts) = (vec![], vec![]);
        let threat = Threats::new(self);
        let hint = self.center_hint();
        let returns = [self.return_tree(5), self.return_tree(7)];
        let frontiers: Vec<_> = self
            .tiles
            .iter()
            .filter_map(|(&p, f)| {
                (matches!(f.value, Terrain::Floor | Terrain::Spawn)
                    && Dir::ALL.into_iter().any(|d| {
                        d.step(p)
                            .is_some_and(|q| self.terrain(q) == Terrain::Unknown)
                    }))
                .then_some(p)
            })
            .collect();
        let mut views = HashMap::<(Pos, Dir), View>::new();
        // Cover the likely first choice of each earlier scout, not its entire
        // option set. This is a soft overlap estimate before analyze() runs.
        let mut covered = HashSet::new();
        for (mouse, a) in self.mice.iter().enumerate() {
            let start = a.mouse.pos;
            let speed = a.mouse.speed();
            let tree = self.tree(a, &threat, false);
            if self.trap_active(start, self.now) {
                continue;
            } // a trigger at phase 1 interrupts this turn
            let extent = tree.values().map(|v| v.ticks).max().unwrap_or(0);
            let mut add = |k: Kind,
                           target: Pos,
                           arrival: Pos,
                           qty: i32,
                           age: i32,
                           eta: i32,
                           h: u32,
                           face: Option<Dir>,
                           action: Action| {
                let s = if k == Kind::Boots { 7 } else { speed };
                let (onward, basis) = if self.exit.is_some() {
                    match returns[usize::from(s == 7)].get(&arrival) {
                        Some(&(n, crosses_trap)) => (
                            turns(n, s),
                            if crosses_trap || self.trap(arrival).is_some() {
                                Onward::TrapEstimate
                            } else {
                                Onward::Known
                            },
                        ),
                        None => (self.remaining.saturating_add(1), Onward::NoKnownRoute),
                    }
                } else if let Some((c, _)) = hint {
                    let steps =
                        (f64::from(arrival.0) - c.0).abs() + (f64::from(arrival.1) - c.1).abs();
                    (
                        ((1.4 * steps / f64::from(s)).ceil() as i32).max(1),
                        Onward::CenterEstimate,
                    )
                } else {
                    (1 + turns(extent / 2, s), Onward::ExplorationEstimate)
                };
                let hazard = f64::from(h) / 1000. + if k == Kind::Enemy { 0.12 } else { 0. };
                state.options.push(OptionPath {
                    mouse,
                    target,
                    kind: k,
                    amount: qty,
                    turns: eta,
                    onward,
                    risk: 1. - (-hazard).exp(),
                    age,
                });
                details.push(OptionDetail {
                    onward: basis,
                    confidence: 1. / (1. + f64::from(age) / 4.),
                    arrival,
                    facing: face,
                    engagement: if k != Kind::Enemy {
                        None
                    } else if let Action::Dash { boost, .. } = &action {
                        Some(Engagement::Dash { boost: *boost })
                    } else {
                        Some(Engagement::Approach)
                    },
                });
                drafts.push(Draft { action });
            };
            for (&p, f) in &self.loot {
                let Some(n) = tree.get(&p) else { continue };
                for &(r, qty) in &f.value {
                    add(
                        kind(r),
                        p,
                        p,
                        if matches!(r, Resource::Coins | Resource::Cheese) {
                            qty
                        } else {
                            1
                        },
                        f.age(self.now),
                        turns(n.ticks, speed).max(1),
                        n.hazard,
                        None,
                        self.walk(a, &tree, p, None),
                    );
                }
            }
            for (&p, f) in &self.bags {
                if let Some(n) = tree.get(&p) {
                    add(
                        Kind::Bag,
                        p,
                        p,
                        0,
                        f.age(self.now),
                        turns(n.ticks, speed).max(1),
                        n.hazard,
                        None,
                        self.walk(a, &tree, p, None),
                    );
                }
            }
            if let Some(p) = self.exit {
                if let Some(n) = tree.get(&p) {
                    add(
                        Kind::Exit,
                        p,
                        p,
                        1,
                        self.labels[&p].age(self.now),
                        turns(n.ticks, speed).max(1),
                        n.hazard,
                        None,
                        self.walk(a, &tree, p, None),
                    );
                }
            }
            let current: Vec<_> = self
                .enemies
                .values()
                .filter(|e| e.turn == self.now)
                .map(|e| &e.value)
                .collect();
            let dash = (a.dash_ready == Some(true)
                && current
                    .iter()
                    .any(|e| e.seen_by.contains(&a.mouse.id) && e.immune == Some(false)))
            .then(|| self.tree(a, &threat, true));
            for e in current {
                if e.hp <= 0 {
                    continue;
                }
                let stage = a.facing.opposite().step(e.pos);
                if let Some((dt, p, n)) = dash
                    .as_ref()
                    .and_then(|dt| stage.and_then(|p| dt.get(&p).map(|n| (dt, p, n))))
                    .filter(|(_, _, n)| {
                        e.seen_by.contains(&a.mouse.id)
                            && e.immune == Some(false)
                            && n.ticks
                                <= 8 + i32::from(a.mouse.boots) * 2
                                    + if a.mouse.cheese > 0 { 3 } else { 0 }
                    })
                {
                    let mut v = path(dt, p);
                    v.push(e.pos);
                    add(
                        Kind::Enemy,
                        e.pos,
                        p,
                        e.coins,
                        0,
                        1,
                        n.hazard,
                        Some(a.facing),
                        Action::Dash {
                            target: e.id.clone(),
                            path: v,
                            boost: n.ticks > 8 + i32::from(a.mouse.boots) * 2,
                        },
                    );
                    continue;
                }
                // Visible to the team only, cooldown unknown, etc.: approach a
                // known adjacent cell. Aim when stationary and reassess next turn.
                let approach = Dir::ALL
                    .into_iter()
                    .filter_map(|face| {
                        let p = face.opposite().step(e.pos)?;
                        if self.exit == Some(p) {
                            return None;
                        }
                        let n = tree.get(&p)?;
                        Some((n.ticks, n.hazard, p, face))
                    })
                    .min();
                if let Some((ticks, h, p, face)) = approach {
                    add(
                        Kind::Enemy,
                        e.pos,
                        p,
                        e.coins,
                        0,
                        (turns(ticks, speed)
                            + i32::from(
                                Dir::between(tree[&p].prev, p).unwrap_or(a.facing) != face,
                            ))
                        .max(1),
                        h,
                        Some(face),
                        self.walk(a, &tree, p, Some(face)),
                    );
                }
            }
            let mut scouts = vec![];
            for &p in &frontiers {
                let Some(n) = tree.get(&p) else { continue };
                let arrival_face = Dir::between(n.prev, p).unwrap_or(a.facing);
                let mut best = None;
                for face in Dir::ALL {
                    if self
                        .poses
                        .get(&(p, face))
                        .is_some_and(|&t| self.now.saturating_sub(t) < 4)
                    {
                        continue;
                    }
                    let v = views
                        .entry((p, face))
                        .or_insert_with(|| self.scout_view(p, face, &threat));
                    let gain = v
                        .iter()
                        .map(|(q, w)| w * if covered.contains(q) { 0.25 } else { 1. })
                        .sum::<f64>();
                    if gain < 0.5 {
                        continue;
                    }
                    let eta = (turns(n.ticks, speed) + i32::from(face != arrival_face)).max(1);
                    let score = gain * self.ring_bonus(p, start, hint)
                        / (f64::from(eta) * (1. + f64::from(n.hazard) / 1000.));
                    if best.as_ref().is_none_or(|(v, _, _, _)| score > *v) {
                        best = Some((score, face, gain, eta));
                    }
                }
                if let Some((score, face, gain, eta)) = best {
                    scouts.push((score, p, face, gain, eta));
                }
            }
            scouts.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            if let Some((_, p, face, _, _)) = scouts.first() {
                covered.extend(views[&(*p, *face)].iter().map(|v| v.0));
            }
            // Bound analyzer fan-out while preserving alternatives per scout.
            for (_, p, face, gain, eta) in scouts.into_iter().take(16) {
                add(
                    Kind::Frontier,
                    p,
                    p,
                    gain.round() as i32,
                    self.tiles[&p].age(self.now),
                    eta,
                    tree[&p].hazard,
                    Some(face),
                    self.walk(a, &tree, p, Some(face)),
                );
            }
        }
        (state, details, drafts)
    }
}
