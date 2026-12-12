//! Observation-only survey of possible exit plazas.
use crate::{
    api::{Arena, P2},
    engine::TeamCmd,
    navigator::Navigator,
};
use std::collections::{HashMap, HashSet, VecDeque};

const GENES: [i32; 6] = [4, 1, 10, 3, 0, 6];
const DIRECTIONS: [P2; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
const FACINGS: [&str; 4] = ["up", "right", "down", "left"];
const SEARCH_LIMIT: usize = 28;
const SPAWN_BUFFER: u32 = 6;

#[derive(Default)]
pub struct Policy {
    navigator: Navigator,
    round: Option<String>,
    floor: HashSet<P2>,
    walls: HashSet<P2>,
    spawn: HashSet<P2>,
    tested: HashSet<P2>,
    traps: HashMap<P2, u32>,
    expedition_active: bool,
    exit_found: bool,
    previous_probe: Option<Probe>,
    candidates: Vec<Candidate>,
}

struct Probe {
    mouse: String,
    path: Vec<P2>,
    target: P2,
}

struct Candidate {
    position: P2,
    support: i32,
}

fn plus([x, y]: P2, [dx, dy]: P2) -> P2 {
    [x + dx, y + dy]
}

fn span([x, y]: P2, [u, v]: P2) -> u32 {
    x.abs_diff(u) + y.abs_diff(v)
}

fn phase([x, y]: P2) -> usize {
    (2 * x.rem_euclid(2) + y.rem_euclid(2)) as usize
}

impl Policy {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Self::default()
            };
        }

        // A replaced route is private to the surveyor. Do not let the
        // navigator infer a spawn cell from the path it originally proposed.
        let mut adjusted = None;
        let last = self.previous_probe.take();
        if let Some(probe) = &last {
            if let Some(outcome) = a.moves.iter().find(|m| m.mouse_id == probe.mouse) {
                if outcome.reason == "spawn" {
                    if let Some(&rejected) = probe.path.get(outcome.steps as usize) {
                        self.spawn.insert(rejected);
                    }
                    let mut view = a.clone();
                    view.moves.retain(|m| m.mouse_id != probe.mouse);
                    adjusted = Some(view);
                }
            }
        }
        let mut cmd =
            self.navigator
                .decide_variant(adjusted.as_ref().unwrap_or(a), GENES, remaining, 2);
        self.exit_found |= a.moves.iter().any(|m| {
            !m.alive
                && m.completed
                && m.reason.is_empty()
                && matches!(m.action.as_str(), "move" | "dash")
        });
        if self.exit_found {
            return cmd;
        }

        let mut map_changed = false;
        for &p in &a.walls {
            map_changed |= self.walls.insert(p);
            map_changed |= self.floor.remove(&p);
            map_changed |= self.spawn.remove(&p);
        }
        let occupant_cells = a.mice.iter().chain(&a.enemy).map(|m| m.position);
        for p in a.cells.iter().copied().chain(occupant_cells.clone()) {
            map_changed |= self.floor.insert(p);
            map_changed |= self.walls.remove(&p);
        }
        if !self.expedition_active {
            self.spawn.extend(a.mice.iter().map(|m| m.position));
        }
        self.expedition_active = !a.mice.is_empty();
        self.tested.extend(occupant_cells);
        for trap in &a.trap_events {
            if matches!(trap.kind.as_str(), "hatch" | "teleport") {
                self.traps
                    .insert(trap.position, a.turn_no.saturating_sub(1));
            }
        }

        if map_changed {
            let lattice = self.lattice_phase();
            self.candidates = self
                .floor
                .iter()
                .filter_map(|&p| self.plaza(p, lattice))
                .collect();
        }
        let candidates: Vec<_> = self
            .candidates
            .iter()
            .filter(|c| !self.tested.contains(&c.position) && !self.near_spawn(c.position))
            .collect();
        if candidates.is_empty() {
            return cmd;
        }

        let endpoints: HashMap<_, _> = cmd
            .mice
            .iter()
            .filter_map(|order| {
                let p = order.path.as_ref()?.last()?;
                Some((order.id.as_str(), *p))
            })
            .collect();
        // Keep the baseline if it already plans to test a plausible plaza.
        if candidates
            .iter()
            .any(|c| endpoints.values().any(|&p| p == c.position))
        {
            return cmd;
        }

        let danger = self.ball_cells(a);
        let mut best = None;
        for (index, order) in cmd.mice.iter().enumerate() {
            let Some(mouse) = a.mice.iter().find(|m| m.id == order.id) else {
                continue;
            };
            if order.heal.is_some() || mouse.speed == 0 || self.near_spawn(mouse.position) {
                continue;
            }
            let reserved: HashSet<_> = a
                .mice
                .iter()
                .filter(|m| m.id != mouse.id)
                .map(|m| m.position)
                .chain(a.enemy.iter().map(|m| m.position))
                .chain(
                    endpoints
                        .iter()
                        .filter(|(id, _)| **id != mouse.id)
                        .map(|(_, &p)| p),
                )
                .collect();
            let speed = mouse.speed as usize;
            let limit = SEARCH_LIMIT.min(speed.saturating_mul(remaining as usize));
            if !candidates
                .iter()
                .any(|c| span(mouse.position, c.position) as usize <= limit)
            {
                continue;
            }
            let may_step = |p| {
                self.floor.contains(&p)
                    && !self.spawn.contains(&p)
                    && !danger.contains(&p)
                    && self
                        .traps
                        .get(&p)
                        .is_none_or(|&turn| a.turn_no.saturating_sub(turn) < 6)
            };
            let routes = routes(mouse.position, speed, limit, &reserved, may_step);
            for candidate in &candidates {
                let target = candidate.position;
                let Some(&(_, distance)) = routes.get(&target) else {
                    continue;
                };
                if reserved.contains(&target) {
                    continue;
                }
                let continuing = last
                    .as_ref()
                    .is_some_and(|p| p.mouse == mouse.id && p.target == target);
                let value = (
                    4 * candidate.support + 4 * i32::from(continuing)
                        - 3 * distance as i32
                        - 2 * mouse.pocket.coins as i32,
                    candidate.support,
                    target,
                );
                if best.as_ref().is_some_and(|(rank, old, _, _)| {
                    value < *rank || (value == *rank && index >= *old)
                }) {
                    continue;
                }
                let mut path = path_to(mouse.position, target, &routes);
                path.truncate(speed);
                if path.is_empty() {
                    continue;
                }
                if path.len() == speed && order.path.as_ref().and_then(|p| p.last()) == path.last()
                {
                    continue;
                }
                best = Some((value, index, target, path));
            }
        }

        if let Some((_, index, target, path)) = best {
            let order = &mut cmd.mice[index];
            self.previous_probe = Some(Probe {
                mouse: order.id.clone(),
                path: path.clone(),
                target,
            });
            order.path = Some(path);
            order.facing = None;
        }
        cmd
    }

    fn near_spawn(&self, p: P2) -> bool {
        self.spawn.iter().any(|&s| span(s, p) <= SPAWN_BUFFER)
    }

    // A turn or branch in an ordinary maze corridor lies on the two-cell
    // lattice. Rings and plazas add exceptions, so weak votes are ignored.
    fn lattice_phase(&self) -> Option<usize> {
        let mut votes = [0; 4];
        for &p in &self.floor {
            let neighbor = |dir: usize| self.floor.contains(&plus(p, DIRECTIONS[dir]));
            if (neighbor(0) || neighbor(2)) && (neighbor(1) || neighbor(3)) {
                let degree = (0..4).filter(|&dir| neighbor(dir)).count();
                votes[phase(p)] += degree - 1;
            }
        }
        let mut ranked = std::array::from_fn::<_, 4, _>(|i| (votes[i], i));
        ranked.sort_unstable();
        let (first, guessed) = ranked[3];
        let (second, _) = ranked[2];
        (first >= 8 && first >= 2 * second + 3).then_some(guessed)
    }

    fn plaza(&self, p: P2, lattice: Option<usize>) -> Option<Candidate> {
        let mut support = 0;
        let mut corners = 0;
        let mut arms = 0;
        for dx in -1..=1 {
            for dy in -1..=1 {
                let q = plus(p, [dx, dy]);
                if self.walls.contains(&q) {
                    return None;
                }
                if self.floor.contains(&q) {
                    support += 1;
                    corners += i32::from(dx != 0 && dy != 0);
                    arms += i32::from((dx == 0) != (dy == 0));
                }
            }
        }
        let on_lattice = lattice == Some(phase(p));
        let plausible = support >= 7 || (on_lattice && support >= 5);
        if !plausible || corners == 0 || arms < 2 {
            return None;
        }
        let support = 2 * support + corners + if on_lattice { 4 } else { 0 };
        Some(Candidate {
            position: p,
            support,
        })
    }

    fn ball_cells(&self, a: &Arena) -> HashSet<P2> {
        let mut cells = HashSet::new();
        for ball in a.traps.iter().filter(|b| b.active && b.kind == "ball") {
            let mut p = ball.position;
            cells.insert(p);
            if let Some(mut dir) = FACINGS.iter().position(|&s| s == ball.facing) {
                for _ in 0..crate::params::Params::default().ball_speed {
                    if self.walls.contains(&plus(p, DIRECTIONS[dir])) {
                        dir = (dir + 2) % 4;
                    }
                    p = plus(p, DIRECTIONS[dir]);
                    if !self.floor.contains(&p) || self.spawn.contains(&p) {
                        break;
                    }
                    cells.insert(p);
                }
            }
        }
        cells
    }
}

fn routes(
    start: P2,
    speed: usize,
    limit: usize,
    reserved: &HashSet<P2>,
    may_step: impl Fn(P2) -> bool,
) -> HashMap<P2, (P2, usize)> {
    let mut steps = HashMap::from([(start, (start, 0))]);
    let mut queue = VecDeque::from([start]);
    while let Some(p) = queue.pop_front() {
        let depth = steps[&p].1 + 1;
        if depth > limit {
            continue;
        }
        for d in DIRECTIONS {
            let q = plus(p, d);
            if steps.contains_key(&q) || !may_step(q) || (depth == speed && reserved.contains(&q)) {
                continue;
            }
            steps.insert(q, (p, depth));
            queue.push_back(q);
        }
    }
    steps
}

fn path_to(start: P2, mut end: P2, steps: &HashMap<P2, (P2, usize)>) -> Vec<P2> {
    let mut path = Vec::new();
    while end != start {
        path.push(end);
        end = steps[&end].0;
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult};

    fn mouse(position: P2) -> MouseDto {
        MouseDto {
            id: "scout".into(),
            position,
            hp: 100,
            speed: 5,
            ..MouseDto::default()
        }
    }

    #[test]
    fn infers_lattice_and_checks_plaza_before_all_corners_are_visible() {
        let mut policy = Policy::default();
        for i in 0..10 {
            let joint = [-15 + 2 * i, 19];
            policy
                .floor
                .extend([joint, plus(joint, [0, 1]), plus(joint, [1, 0])]);
        }
        let target = [17, 15];
        policy
            .floor
            .extend([target, [16, 15], [17, 14], [17, 16], [18, 14]]);
        assert_eq!(policy.lattice_phase(), Some(phase(target)));
        assert!(policy.plaza(target, None).is_none());
        assert!(policy.plaza(target, policy.lattice_phase()).is_some());

        policy.walls.insert([18, 16]);
        assert!(policy.plaza(target, policy.lattice_phase()).is_none());
    }

    #[test]
    fn revised_observations_invalidate_cached_plazas() {
        let mut policy = Policy::default();
        let target = [17, 15];
        let corner = [18, 16];
        let mut a = Arena {
            cells: (-1..=1)
                .flat_map(|x| (-1..=1).map(move |y| plus(target, [x, y])))
                .collect(),
            ..Arena::default()
        };
        policy.decide(&a, 100);
        assert!(policy.candidates.iter().any(|c| c.position == target));

        a.cells.clear();
        a.walls.push(corner);
        policy.decide(&a, 99);
        assert!(!policy.floor.contains(&corner));
        assert!(!policy.candidates.iter().any(|c| c.position == target));

        a.cells.push(corner);
        a.walls.clear();
        policy.decide(&a, 98);
        assert!(!policy.walls.contains(&corner));
        assert!(policy.candidates.iter().any(|c| c.position == target));
    }

    #[test]
    fn scout_routes_around_reserved_endpoint() {
        let floor = HashSet::from([[0, 0], [1, 0], [2, 0], [1, 1], [2, 1], [3, 1]]);
        let steps = routes([0, 0], 2, 4, &HashSet::from([[2, 0]]), |p| {
            floor.contains(&p)
        });
        assert_eq!(
            path_to([0, 0], [3, 1], &steps),
            vec![[1, 0], [1, 1], [2, 1], [3, 1]]
        );
    }

    #[test]
    fn probes_a_five_cell_plaza_and_returns_to_baseline_after_evacuation() {
        let mut policy = Policy::default();
        let mut nav = Navigator::default();
        let mut a = Arena {
            round_id: "one".into(),
            mice: vec![mouse([0, 11])],
            ..Arena::default()
        };
        policy.decide(&a, 100);
        nav.decide_variant(&a, GENES, 100, 2);

        a.turn_no = 1;
        a.mice[0].position = [8, 11];
        a.cells.extend((8..=11).map(|x| [x, 11]));
        a.cells.extend([[11, 10], [11, 12], [12, 10]]);
        for i in 0..10 {
            let joint = [-15 + 2 * i, 19];
            a.cells
                .extend([joint, plus(joint, [0, 1]), plus(joint, [1, 0])]);
        }
        let baseline = nav.decide_variant(&a, GENES, 99, 2);
        let cmd = policy.decide(&a, 99);
        assert_ne!(baseline.mice[0].path, cmd.mice[0].path);
        assert_eq!(
            cmd.mice[0].path.as_deref(),
            Some(&[[9, 11], [10, 11], [11, 11]][..])
        );

        a.turn_no = 2;
        a.mice.clear();
        a.moves.push(MoveResult {
            mouse_id: "scout".into(),
            position: [11, 11],
            action: "move".into(),
            completed: true,
            ..MoveResult::default()
        });
        policy.decide(&a, 98);
        nav.decide_variant(&a, GENES, 98, 2);
        assert!(policy.exit_found);
        a.turn_no = 3;
        a.moves.clear();
        a.mice.push(mouse([8, 11]));
        assert_eq!(
            policy.decide(&a, 97).mice,
            nav.decide_variant(&a, GENES, 97, 2).mice
        );

        a.round_id = "two".into();
        policy.decide(&a, 100);
        assert!(!policy.exit_found);
        assert!(!policy.tested.contains(&[0, 11]));
    }
}
