//! Shared, observation-only navigation for a single team and round.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    engine::TeamCmd,
};
use std::collections::{HashMap, HashSet, VecDeque};

const NONE: usize = usize::MAX;
const FAR: i32 = i32::MAX / 4;
const PROBE_PATIENCE: u32 = 12;
const PROBE_RETRY_DELAY: u32 = 30;
const DIRECTIONS: [P2; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
const FACINGS: [&str; 4] = ["up", "right", "down", "left"];

#[derive(Clone, Copy)]
struct Genes {
    scouts: usize,
    horizon: u32,
    center: i32,
    load: u32,
    risk: i32,
    explore: i32,
}

impl From<[i32; 6]> for Genes {
    fn from([scouts, horizon, center, load, risk, explore]: [i32; 6]) -> Self {
        Self {
            scouts: scouts.clamp(1, 10) as usize,
            horizon: horizon.clamp(1, 10) as u32,
            center: center.clamp(0, 10),
            load: load.clamp(1, 5) as u32,
            risk: risk.clamp(0, 10),
            explore: explore.clamp(1, 10),
        }
    }
}

struct Cell {
    pos: P2,
    edges: [usize; 4],
    unknown: u8,
    spawn: bool,
    last_end: Option<u32>,
    coins: u32,
    cheese: u32,
    bag: bool,
    kit: u8,
    trap: Option<(u32, i32)>,
    static_armed_at: Option<u32>,
}

impl Cell {
    fn new(pos: P2) -> Self {
        Self {
            pos,
            edges: [NONE; 4],
            unknown: 0b1111,
            spawn: false,
            last_end: None,
            coins: 0,
            cheese: 0,
            bag: false,
            kit: 0,
            trap: None,
            static_armed_at: None,
        }
    }
}

fn add([x, y]: P2, [dx, dy]: P2) -> P2 {
    [x + dx, y + dy]
}

fn distance([x, y]: P2, [a, b]: P2) -> i32 {
    (x - a).abs() + (y - b).abs()
}

fn field_at(field: &[i32], node: usize) -> i32 {
    field.get(node).copied().unwrap_or(FAR)
}

fn progress(field: &[i32], start: usize, end: usize) -> i32 {
    match (field_at(field, start), field_at(field, end)) {
        (FAR, FAR) | (_, FAR) => 0,
        (FAR, _) => 2,
        (a, b) => a - b,
    }
}

#[derive(Default)]
pub struct Navigator {
    round: Option<String>,
    cells: Vec<Cell>,
    nodes: HashMap<P2, usize>,
    walls: HashSet<P2>,
    previous_paths: HashMap<String, Vec<P2>>,
    was_active: bool,
    trip_turn: u32,
    trip_origin: P2,
    trip_radius: i32,
    roles: HashMap<String, usize>,
    crossed: HashSet<String>,
    inward: [i32; 2],
    anchors: Vec<P2>,
    exit: Option<usize>,
    variant: u8,
    probe: Option<usize>,
    home: Vec<i32>,
    probe_route: Vec<i32>,
    probe_progress: Option<ProbeProgress>,
    probe_retry: HashMap<usize, u32>,
    branches: Vec<ScoutBranch>,
    branch_retry: HashMap<usize, u32>,
    front: [Vec<i32>; 3],
    loot: Vec<i32>,
    last_plan: Option<u32>,
    seen: Vec<(u32, usize)>,
    search_id: u32,
    local: Vec<Step>,
}

#[derive(Clone, Copy)]
struct Step {
    node: usize,
    depth: u32,
    parent: usize,
    danger: i32,
}

struct ProbeProgress {
    closest: i32,
    last_improvement: u32,
}

struct ScoutBranch {
    mouse: String,
    goal: usize,
    route: Vec<i32>,
    progress: ProbeProgress,
}

impl ProbeProgress {
    fn stalled(&mut self, distance: i32, turn: u32) -> bool {
        if distance < self.closest {
            self.closest = distance;
            self.last_improvement = turn;
        }
        turn.saturating_sub(self.last_improvement) >= PROBE_PATIENCE
    }
}

#[derive(Clone, Copy)]
enum Job {
    Evacuate,
    Harvest,
    Probe,
    Scout(usize),
    Branch(usize),
    Gather,
}

impl Navigator {
    pub fn decide(&mut self, a: &Arena, genes: [i32; 6], remaining: u32) -> TeamCmd {
        self.decide_variant(a, genes, remaining, 0)
    }

    pub fn probe_position(&self) -> Option<P2> {
        self.probe.map(|key| self.cells[key].pos)
    }

    pub fn decide_variant(
        &mut self,
        a: &Arena,
        genes: [i32; 6],
        remaining: u32,
        variant: u8,
    ) -> TeamCmd {
        let genes = Genes::from(genes);
        let variant = match variant {
            1..=4 => variant,
            _ => 0,
        };
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Self::default()
            };
        }
        let mut refresh = self.observe(a);
        if self.variant != variant {
            self.variant = variant;
            self.probe = None;
            self.probe_progress = None;
            self.probe_retry.clear();
            self.branches.clear();
            self.branch_retry.clear();
            self.last_plan = None;
        }
        if a.mice.is_empty() {
            return TeamCmd::default();
        }
        let turn = a.turn_no;
        if let Some(progress) = &mut self.probe_progress {
            let closest = a
                .mice
                .iter()
                .map(|m| field_at(&self.probe_route, self.nodes[&m.position]))
                .min()
                .unwrap_or(FAR);
            refresh |= closest == FAR || progress.stalled(closest, turn);
        }
        if refresh
            || self
                .last_plan
                .is_none_or(|last| turn.saturating_sub(last) >= genes.horizon)
        {
            self.replan(a, genes);
        }

        let probing = self.probe.and_then(|_| {
            a.mice
                .iter()
                .filter_map(|mouse| {
                    let d = field_at(&self.probe_route, self.nodes[&mouse.position]);
                    let coins = mouse.pocket.coins;
                    let rank = if variant == 0 {
                        (d + 4 * coins as i32, 0)
                    } else {
                        (d, coins)
                    };
                    (d != FAR).then_some((rank, &mouse.id))
                })
                .min()
                .map(|(_, id)| id.as_str())
        });
        let mut scouts: Vec<_> = a.mice.iter().map(|m| m.id.as_str()).collect();
        scouts.sort_by_key(|&id| (self.roles.get(id).copied().unwrap_or(NONE), id));
        let active_scouts = scouts.len().min(genes.scouts);

        let mut orders = Vec::with_capacity(a.mice.len());
        for mouse in &a.mice {
            let at = self.nodes[&mouse.position];
            let home = field_at(&self.home, at);
            let coins = mouse.pocket.coins;
            let travel = home.div_euclid(mouse.speed.max(1) as i32);
            let nearby_loot = field_at(&self.loot, at);
            let returning = variant == 4 && self.exit.is_some();
            let leaving = home != FAR
                && (coins >= genes.load
                    || remaining as i32 <= travel + 12
                    || if returning {
                        a.mice.len() <= 3
                    } else {
                        (coins > 0 && nearby_loot > 12)
                            || (a.mice.len() <= 3 && home <= 24 && nearby_loot > 6)
                            || (home <= 12 && nearby_loot > 18)
                            || (turn.saturating_sub(self.trip_turn) > 160 && nearby_loot > 8)
                    });
            let role = scouts.iter().position(|&id| id == mouse.id).unwrap_or(NONE);
            let job = if leaving {
                Job::Evacuate
            } else if returning {
                Job::Harvest
            } else if probing == Some(mouse.id.as_str()) {
                Job::Probe
            } else if self.exit.is_none() && role < active_scouts {
                self.branches
                    .iter()
                    .position(|branch| branch.mouse == mouse.id)
                    .map_or(Job::Scout(role % self.front.len()), Job::Branch)
            } else {
                Job::Gather
            };
            let order = match job {
                Job::Evacuate => (0, u32::MAX - coins, home),
                Job::Probe => (1, 0, field_at(&self.probe_route, at)),
                Job::Scout(_) | Job::Branch(_) => (2, role as u32, 0),
                Job::Gather | Job::Harvest => (3, u32::MAX - coins, home),
            };
            orders.push((order, mouse, at, job));
        }
        orders.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let mut occupied: HashSet<_> = orders.iter().map(|entry| entry.2).collect();
        let dangers = self.ball_routes(a);
        let mut cmd = TeamCmd::default();
        self.previous_paths.clear();
        for (_, mouse, at, job) in orders {
            occupied.remove(&at);
            let mut action = MouseCmd {
                id: mouse.id.clone(),
                ..MouseCmd::default()
            };
            if mouse.hp <= 50 && mouse.pocket.cheese > 0 && !dangers.contains(&at) {
                action.heal = Some(1);
                occupied.insert(at);
            } else if let Some((end, path)) =
                self.route(mouse, at, job, genes, turn, &occupied, &dangers)
            {
                occupied.insert(end);
                self.previous_paths.insert(mouse.id.clone(), path.clone());
                action.path = Some(path);
            } else {
                occupied.insert(at);
                let facing = FACINGS
                    .iter()
                    .position(|&dir| dir == mouse.facing)
                    .unwrap_or(0);
                let scan = (0..4)
                    .find(|&dir| self.cells[at].unknown & (1 << dir) != 0)
                    .unwrap_or((facing + 1) % 4);
                action.facing = Some(FACINGS[scan].into());
            }
            cmd.mice.push(action);
        }
        cmd
    }

    fn observe(&mut self, a: &Arena) -> bool {
        let spawned = !a.mice.is_empty() && !self.was_active;
        self.was_active = !a.mice.is_empty();
        let mut refresh = spawned;
        for &wall in &a.walls {
            if self.walls.insert(wall) {
                for (dir, delta) in DIRECTIONS.into_iter().enumerate() {
                    if let Some(&next) = self.nodes.get(&add(wall, delta)) {
                        self.cells[next].unknown &= !(1 << ((dir + 2) % 4));
                    }
                }
            }
        }
        for &p in &a.cells {
            let key = self.insert(p);
            let cell = &mut self.cells[key];
            cell.coins = 0;
            cell.cheese = 0;
            cell.bag = false;
            cell.kit = 0;
        }
        for pile in &a.coins {
            let [x, y] = pile.position;
            let n = pile.amount_or_one();
            let key = self.insert([x, y]);
            self.cells[key].coins = n;
        }
        for pile in &a.cheese {
            let [x, y] = pile.position;
            let n = pile.amount_or_one();
            let key = self.insert([x, y]);
            self.cells[key].cheese = n;
        }
        for bag in &a.bags {
            let key = self.insert(bag.position);
            self.cells[key].bag = true;
        }
        for (index, items) in [&a.boots, &a.belts, &a.caps, &a.armors]
            .into_iter()
            .enumerate()
        {
            for &p in items {
                let key = self.insert(p);
                self.cells[key].kit |= 1 << index;
            }
        }
        for event in &a.trap_events {
            let key = self.insert(event.position);
            if matches!(event.kind.as_str(), "hatch" | "teleport") {
                self.cells[key].static_armed_at = Some(a.turn_no.saturating_sub(1) + 6);
            }
            let cost = if event.kind == "hatch" { 6 } else { 4 };
            self.cells[key].trap = Some((a.turn_no.saturating_sub(1), cost));
        }
        for outcome in &a.moves {
            if outcome.reason == "spawn" {
                if let Some(&p) = self
                    .previous_paths
                    .get(&outcome.mouse_id)
                    .and_then(|path| path.get(outcome.steps as usize))
                {
                    if let Some(&key) = self.nodes.get(&p) {
                        refresh |= !self.cells[key].spawn;
                        self.cells[key].spawn = true;
                    }
                }
            }
            if !outcome.alive
                && outcome.completed
                && outcome.reason.is_empty()
                && matches!(outcome.action.as_str(), "move" | "dash")
            {
                let key = self.insert(outcome.position);
                refresh |= self.exit != Some(key);
                self.exit = Some(key);
            }
        }
        if spawned {
            self.start_trip(a);
        }
        for mouse in &a.mice {
            let key = self.insert(mouse.position);
            if self.probe == Some(key) && self.cells[key].last_end.is_none() {
                refresh = true;
            }
            self.cells[key].last_end = Some(a.turn_no);
            if mouse.immunity_turns > 0
                && a.turn_no.saturating_sub(self.trip_turn) <= 24
                && self.crossed.insert(mouse.id.clone())
            {
                self.inward[0] += mouse.position[0] - self.trip_origin[0];
                self.inward[1] += mouse.position[1] - self.trip_origin[1];
            }
        }
        refresh
    }

    fn start_trip(&mut self, a: &Arena) {
        self.trip_turn = a.turn_no;
        self.crossed.clear();
        self.inward = [0; 2];
        self.roles.clear();
        let n = a.mice.len() as i32;
        let sum = a
            .mice
            .iter()
            .fold([0, 0], |sum, mouse| add(sum, mouse.position));
        self.trip_origin = [sum[0].div_euclid(n), sum[1].div_euclid(n)];
        self.trip_radius = a
            .mice
            .iter()
            .map(|m| distance(self.trip_origin, m.position))
            .max()
            .unwrap_or(0);
        if self
            .anchors
            .iter()
            .all(|&p| distance(p, self.trip_origin) > self.trip_radius + 2)
        {
            self.anchors.push(self.trip_origin);
        }
        let mut mice: Vec<_> = a.mice.iter().collect();
        mice.sort_unstable_by_key(|m| &m.id);
        for (rank, mouse) in mice.into_iter().enumerate() {
            let key = self.insert(mouse.position);
            self.cells[key].spawn = true;
            self.roles.insert(mouse.id.clone(), rank);
        }
    }

    fn insert(&mut self, pos: P2) -> usize {
        if let Some(&index) = self.nodes.get(&pos) {
            return index;
        }
        let index = self.cells.len();
        let mut new = Cell::new(pos);
        for (dir, delta) in DIRECTIONS.into_iter().enumerate() {
            let p = add(pos, delta);
            if let Some(&other) = self.nodes.get(&p) {
                let reverse = (dir + 2) % 4;
                self.cells[other].edges[reverse] = index;
                self.cells[other].unknown &= !(1 << reverse);
                new.edges[dir] = other;
                new.unknown &= !(1 << dir);
            } else if self.walls.contains(&p) {
                new.unknown &= !(1 << dir);
            }
        }
        self.nodes.insert(pos, index);
        self.cells.push(new);
        index
    }

    fn replan(&mut self, a: &Arena, genes: Genes) {
        let turn = a.turn_no;
        self.last_plan = Some(turn);
        self.home = self
            .exit
            .map_or_else(Vec::new, |key| self.field(vec![(0, key)]));
        let observed_distances = if self.variant > 0 && self.exit.is_none() {
            let starts = a
                .mice
                .iter()
                .map(|m| (0, self.nodes[&m.position]))
                .collect();
            self.directional_field(starts, false)
        } else {
            Vec::new()
        };
        self.probe_retry.retain(|_, retry| *retry > turn);
        let held = self.probe.filter(|&key| {
            let nearest = field_at(&observed_distances, key);
            let Some(progress) = &mut self.probe_progress else {
                return false;
            };
            if nearest == FAR {
                return false;
            }
            if progress.stalled(nearest, turn) {
                self.probe_retry
                    .insert(key, turn.saturating_add(PROBE_RETRY_DELAY));
                return false;
            }
            true
        });
        let center = fit_center(&self.anchors);
        let inward_scale = self.inward[0].abs() + self.inward[1].abs();
        let inward = |[x, y]: P2| {
            let [u, v] = self.trip_origin;
            (self.inward[0] * (x - u) + self.inward[1] * (y - v)) / inward_scale.max(1)
        };
        let mut frontier = [Vec::new(), Vec::new(), Vec::new()];
        let mut loot = Vec::new();
        let mut best_probe = None;
        let mut valid_held = None;
        for (key, cell) in self.cells.iter().enumerate() {
            if cell.spawn {
                continue;
            }
            let p = cell.pos;
            let home = field_at(&self.home, key);
            let stocked = cell.coins > 0 || cell.bag;
            if stocked && Some(key) != self.exit {
                let away = if home == FAR { 0 } else { (home / 14).min(9) };
                loot.push((12 - (cell.coins * 3).min(12) as i32 + away, key));
            }
            let remoteness = self
                .anchors
                .iter()
                .map(|&anchor| distance(anchor, p))
                .min()
                .unwrap_or(0);
            let to_center = center.map(|point| distance(point, p));
            let path_length = field_at(&observed_distances, key);
            if self.exit.is_none()
                && cell.last_end.is_none()
                && (self.variant == 0
                    || (path_length != FAR && !self.probe_retry.contains_key(&key)))
            {
                let near_fit = to_center.is_some_and(|d| d <= self.trip_radius + 3);
                let plaza = if remoteness > self.trip_radius * 2 + 3 {
                    if self.open_square(cell) {
                        75
                    } else if self.variant >= 2 {
                        self.partial_square(cell)
                            .map_or(0, |missing| 68 - 12 * missing)
                    } else {
                        0
                    }
                } else {
                    0
                };
                if plaza > 0 || near_fit {
                    let route_value = if self.variant == 0 {
                        4 * i32::from(self.probe == Some(key))
                    } else {
                        -2 * path_length
                    };
                    let value = plaza
                        + to_center.map_or(remoteness.min(50) + inward(p).clamp(-25, 25), |d| {
                            4 * genes.center - d * (4 + genes.center)
                        })
                        + route_value;
                    if held == Some(key) {
                        valid_held = Some(key);
                    }
                    let candidate = (value, p, key);
                    if best_probe.is_none_or(|best| candidate > best) {
                        best_probe = Some(candidate);
                    }
                }
            }
            if cell.unknown != 0 || cell.last_end.is_none() {
                let bias = to_center.map_or_else(
                    || (inward(p) * 2 + remoteness).clamp(-22, 65),
                    |d| 50 - (d * 2).min(72),
                );
                let rank = 18
                    - i32::from(cell.unknown.count_ones() as u8) * 3
                    - (bias * genes.center / 38).clamp(-8, 14)
                    + 7 * i32::from(cell.last_end.is_some());
                let [x, y] = p;
                let [ox, oy] = self.trip_origin;
                let lateral = if self.inward[0].abs() > self.inward[1].abs() {
                    y - oy
                } else {
                    x - ox
                };
                frontier[0].push((rank.max(0), key));
                frontier[1].push(((rank + (lateral / 3).clamp(-6, 6)).max(0), key));
                frontier[2].push(((rank - (lateral / 3).clamp(-6, 6)).max(0), key));
            }
        }
        let next_probe = valid_held.or_else(|| best_probe.map(|(_, _, key)| key));
        if self.variant > 0 && next_probe != self.probe {
            self.probe_progress = next_probe.map(|key| ProbeProgress {
                closest: field_at(&observed_distances, key),
                last_improvement: turn,
            });
        }
        self.probe = next_probe;
        self.probe_route = self
            .probe
            .map_or_else(Vec::new, |key| self.field(vec![(0, key)]));
        if self.variant == 3 && self.exit.is_none() && self.probe.is_none() {
            self.plan_branches(a, genes.scouts, &frontier[0]);
        } else {
            self.branches.clear();
        }
        self.front = frontier.map(|sources| self.field(sources));
        self.loot = self.field(loot);
    }

    fn plan_branches(&mut self, a: &Arena, count: usize, frontier: &[(i32, usize)]) {
        let turn = a.turn_no;
        self.branch_retry.retain(|_, retry| *retry > turn);
        let mut scouts: Vec<_> = a.mice.iter().collect();
        scouts.sort_unstable_by_key(|m| (self.roles.get(&m.id).copied().unwrap_or(NONE), &m.id));
        scouts.truncate(count);

        for mut branch in std::mem::take(&mut self.branches) {
            let Some(mouse) = scouts.iter().find(|m| m.id == branch.mouse) else {
                continue;
            };
            let goal = &self.cells[branch.goal];
            // A scout that reached a frontier already revealed what it could from that cell.
            if goal
                .last_end
                .is_some_and(|last| turn.saturating_sub(last) < 4)
            {
                continue;
            }
            if branch.route.len() != self.cells.len() {
                branch.route = self.field(vec![(0, branch.goal)]);
            }
            let steps = field_at(&branch.route, self.nodes[&mouse.position]);
            if steps == FAR || steps == 0 || (goal.unknown == 0 && goal.last_end.is_some()) {
                continue;
            }
            if branch.progress.stalled(steps, turn) {
                self.branch_retry
                    .insert(branch.goal, turn.saturating_add(PROBE_RETRY_DELAY));
                continue;
            }
            self.branches.push(branch);
        }

        for mouse in scouts {
            if self.branches.iter().any(|branch| branch.mouse == mouse.id) {
                continue;
            }
            let at = self.nodes[&mouse.position];
            let reach = self.directional_field(vec![(0, at)], false);
            let best = frontier
                .iter()
                .filter_map(|&(rank, key)| {
                    let steps = reach[key];
                    let cell = &self.cells[key];
                    if steps == FAR
                        || steps == 0
                        || self.branch_retry.contains_key(&key)
                        || cell
                            .last_end
                            .is_some_and(|last| turn.saturating_sub(last) < 4)
                    {
                        return None;
                    }
                    let separation = self
                        .branches
                        .iter()
                        .map(|branch| field_at(&branch.route, key))
                        .min()
                        .unwrap_or(FAR);
                    if separation < 5 {
                        return None;
                    }
                    let overlap = (14 - separation).max(0);
                    let value = rank + 2 * steps + 5 * overlap + 14 * i32::from(cell.unknown == 0);
                    Some((value, steps, cell.pos, key))
                })
                .min();
            if let Some((_, steps, _, goal)) = best {
                self.branches.push(ScoutBranch {
                    mouse: mouse.id.clone(),
                    goal,
                    route: self.field(vec![(0, goal)]),
                    progress: ProbeProgress {
                        closest: steps,
                        last_improvement: turn,
                    },
                });
            }
        }
    }

    fn open_square(&self, cell: &Cell) -> bool {
        [0, 2].into_iter().all(|vertical| {
            let v = cell.edges[vertical];
            v != NONE
                && [1, 3].into_iter().all(|horizontal| {
                    cell.edges[horizontal] != NONE && self.cells[v].edges[horizontal] != NONE
                })
        })
    }

    fn partial_square(&self, cell: &Cell) -> Option<i32> {
        let mut missing = cell.unknown.count_ones() as i32;
        let cardinal = cell.edges.iter().filter(|&&key| key != NONE).count() as i32;
        if cardinal + missing != 4 || missing > 2 {
            return None;
        }
        for dx in [-1, 1] {
            for dy in [-1, 1] {
                let diagonal = add(cell.pos, [dx, dy]);
                if self.walls.contains(&diagonal) {
                    return None;
                }
                missing += i32::from(!self.nodes.contains_key(&diagonal));
            }
        }
        (1..=2).contains(&missing).then_some(missing)
    }

    /// Reverse BFS. Goal delays prioritize targets while preserving shortest
    /// traversable paths to each target that wins a cell.
    fn field(&self, sources: Vec<(i32, usize)>) -> Vec<i32> {
        self.directional_field(sources, true)
    }

    fn directional_field(&self, mut sources: Vec<(i32, usize)>, reverse: bool) -> Vec<i32> {
        if sources.is_empty() {
            return Vec::new();
        }
        sources.sort_unstable();
        let mut sources = sources.into_iter().peekable();
        let mut distance = vec![FAR; self.cells.len()];
        let mut queue: VecDeque<(i32, usize)> = VecDeque::new();
        while !queue.is_empty() || sources.peek().is_some() {
            if let Some(&(cost, key)) = sources.peek() {
                if queue.front().is_none_or(|&(next, _)| cost <= next) {
                    sources.next();
                    if cost < distance[key] {
                        distance[key] = cost;
                        queue.push_front((cost, key));
                    }
                    continue;
                }
            }
            let (cost, from) = queue.pop_front().unwrap();
            if cost != distance[from] {
                continue;
            }
            for to in self.cells[from].edges {
                if to == NONE || cost + 1 >= distance[to] {
                    continue;
                }
                let (origin, destination) = if reverse { (to, from) } else { (from, to) };
                if !self.cells[destination].spawn || self.cells[origin].spawn {
                    distance[to] = cost + 1;
                    queue.push_back((cost + 1, to));
                }
            }
        }
        distance
    }

    fn ball_routes(&self, a: &Arena) -> HashSet<usize> {
        let mut risk = HashSet::new();
        for ball in a.traps.iter().filter(|b| b.active && b.kind == "ball") {
            let Some(&start) = self.nodes.get(&ball.position) else {
                continue;
            };
            let Some(mut dir) = FACINGS.iter().position(|&name| name == ball.facing) else {
                risk.insert(start);
                continue;
            };
            let mut at = start;
            risk.insert(at);
            for _ in 0..crate::params::Params::default().ball_speed {
                let mut next = self.cells[at].edges[dir];
                if next == NONE && self.cells[at].unknown & (1 << dir) == 0 {
                    dir = (dir + 2) % 4;
                    next = self.cells[at].edges[dir];
                }
                if next == NONE {
                    break;
                }
                at = next;
                risk.insert(at);
            }
        }
        risk
    }

    #[allow(clippy::too_many_arguments)]
    fn route(
        &mut self,
        mouse: &MouseDto,
        start: usize,
        job: Job,
        genes: Genes,
        turn: u32,
        occupied: &HashSet<usize>,
        balls: &HashSet<usize>,
    ) -> Option<(usize, Vec<P2>)> {
        let primary = match job {
            Job::Evacuate | Job::Harvest => &self.home,
            Job::Probe => &self.probe_route,
            Job::Scout(group) => &self.front[group],
            Job::Branch(index) => &self.branches[index].route,
            Job::Gather => &self.loot,
        };
        let best_goal = match job {
            Job::Evacuate | Job::Harvest => self.exit,
            Job::Probe => self.probe,
            Job::Branch(index) => Some(self.branches[index].goal),
            _ => None,
        };
        let direct = best_goal.is_some();
        let capacity = 5 + 2 * mouse.equipment.belt;
        let headroom = capacity.saturating_sub(mouse.pocket.coins);
        let risk_factor = 1 + genes.risk + i32::from(mouse.hp <= 75) * 2;
        self.search_id += 1;
        let search = self.search_id;
        self.seen.resize(self.cells.len(), (0, 0));
        self.seen[start] = (search, 0);
        self.local.clear();
        self.local.push(Step {
            node: start,
            depth: 0,
            parent: 0,
            danger: 0,
        });
        let mut i = 0;
        let mut best = None;
        while i < self.local.len() {
            let step = self.local[i];
            let cell = &self.cells[step.node];
            if step.depth > 0 && !occupied.contains(&step.node) {
                let recent = cell
                    .last_end
                    .map_or(18, |last| turn.saturating_sub(last).min(18));
                let novelty =
                    recent as i32 + i32::from(cell.unknown.count_ones() as u8) * genes.explore;
                let coins = cell.coins.min(headroom) as i32;
                let kit = i32::from(cell.kit & 1 != 0 && mouse.equipment.boots == 0) * 18
                    + i32::from(cell.kit & 2 != 0 && mouse.equipment.belt == 0) * 13
                    + i32::from(cell.kit & 4 != 0 && mouse.equipment.cap == 0) * 13
                    + i32::from(cell.kit & 8 != 0 && mouse.equipment.armor == 0) * 6;
                let cheese = i32::from(cell.cheese > 0 && mouse.pocket.cheese < 1) * 14;
                let open_progress = progress(&self.front[0], start, step.node);
                let mut value = match job {
                    Job::Evacuate | Job::Probe => {
                        26 * progress(primary, start, step.node) + coins * 9
                    }
                    Job::Scout(_) => {
                        (12 + genes.explore) * progress(primary, start, step.node)
                            + novelty
                            + coins * 7
                            + kit
                            + cheese
                    }
                    Job::Branch(_) => {
                        (26 + genes.explore) * progress(primary, start, step.node)
                            + novelty / 2
                            + coins * 5
                            + kit
                            + cheese
                    }
                    Job::Harvest => {
                        let before = field_at(primary, start);
                        let after = field_at(primary, step.node);
                        if before == FAR {
                            100 * i32::from(after != FAR) + 18 * open_progress + novelty + 5 * coins
                        } else {
                            let advance = before - after;
                            let extra_steps = step.depth as i32 - advance;
                            let pickup = if extra_steps <= 5 && advance >= -1 {
                                34 * coins + 12 * i32::from(cell.bag && headroom > 0) + kit / 2
                            } else {
                                0
                            };
                            29 * advance + pickup
                        }
                    }
                    Job::Gather => {
                        let loot_progress = if headroom == 0 {
                            0
                        } else {
                            progress(primary, start, step.node)
                        };
                        let explored = if self.exit.is_some() && loot_progress > 0 {
                            3
                        } else {
                            11
                        };
                        loot_progress * 19
                            + explored * open_progress
                            + novelty / 2
                            + coins * 46
                            + i32::from(cell.bag && headroom > 0) * 22
                            + kit
                            + cheese
                    }
                };
                if best_goal == Some(step.node) {
                    value += match job {
                        Job::Branch(_) => 140,
                        Job::Harvest => 32 + 10 * mouse.pocket.coins as i32,
                        _ => 450,
                    };
                } else if self.exit == Some(step.node) {
                    value += if mouse.pocket.coins + cell.coins >= genes.load {
                        80
                    } else {
                        -250
                    };
                }
                value += step.depth as i32;
                value -= risk_factor * step.danger;
                value -= i32::from(cell.spawn) * 30;
                let preference = (value, step.depth, cell.pos, i);
                if best.is_none_or(|old| preference > old) {
                    best = Some(preference);
                }
            }
            if step.depth < mouse.speed && !(direct && best_goal == Some(step.node)) {
                for next in cell.edges {
                    if next == NONE || (self.cells[next].spawn && !cell.spawn) {
                        continue;
                    }
                    let mut danger = i32::from(balls.contains(&next)) * 10;
                    if let Some((last, cost)) = self.cells[next].trap {
                        if turn.saturating_sub(last) >= 6 {
                            danger += cost;
                        }
                    }
                    if mouse.equipment.cap > 0 {
                        danger /= 2;
                    }
                    let next_step = Step {
                        node: next,
                        depth: step.depth + 1,
                        parent: i,
                        danger: step.danger + danger,
                    };
                    let (seen, index) = self.seen[next];
                    if seen != search {
                        self.seen[next] = (search, self.local.len());
                        self.local.push(next_step);
                    } else if self.local[index].depth == next_step.depth
                        && self.local[index].danger > next_step.danger
                    {
                        self.local[index] = next_step;
                    }
                }
            }
            i += 1;
        }
        let (value, _, _, mut index) = best?;
        if value < -50 && !balls.contains(&start) {
            return None;
        }
        let end = self.local[index].node;
        let mut path = Vec::with_capacity(self.local[index].depth as usize);
        while index != 0 {
            let step = self.local[index];
            path.push(self.cells[step.node].pos);
            index = step.parent;
        }
        path.reverse();
        Some((end, path))
    }
}

/// Fit a circle to observed spawn centers, rejecting short arcs and noisy fits.
fn fit_center(points: &[P2]) -> Option<P2> {
    if points.len() < 3 {
        return None;
    }
    let n = points.len() as f64;
    let [x, y] = points.iter().fold([0.0, 0.0], |[x, y], &[u, v]| {
        [x + f64::from(u) / n, y + f64::from(v) / n]
    });
    let (mut xx, mut xy, mut yy, mut a, mut b) = (0., 0., 0., 0., 0.);
    for &[u, v] in points {
        let (u, v) = (f64::from(u) - x, f64::from(v) - y);
        let q = (u * u + v * v) * 0.5;
        xx += u * u;
        xy += u * v;
        yy += v * v;
        a += u * q;
        b += v * q;
    }
    let det = xx * yy - xy * xy;
    if det <= 0.02 * (xx + yy).powi(2) {
        return None;
    }
    let (cx, cy) = (x + (yy * a - xy * b) / det, y + (xx * b - xy * a) / det);
    let radii: Vec<_> = points
        .iter()
        .map(|&[u, v]| (f64::from(u) - cx).hypot(f64::from(v) - cy))
        .collect();
    let radius = radii.iter().sum::<f64>() / n;
    if (cx - x).hypot(cy - y) > 0.75 * radius
        || radii.iter().any(|d| (d - radius).abs() > 0.2 * radius)
    {
        return None;
    }
    Some([cx.round() as i32, cy.round() as i32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MoveResult, Pocket};

    const GENES: [i32; 6] = [3, 5, 6, 3, 4, 7];

    fn mouse(id: &str, position: P2, coins: u32) -> MouseDto {
        MouseDto {
            id: id.into(),
            position,
            speed: 5,
            hp: 100,
            pocket: Pocket { coins, cheese: 0 },
            ..MouseDto::default()
        }
    }

    fn plaza([x, y]: P2) -> impl Iterator<Item = P2> {
        (-1..=1).flat_map(move |dx| (-1..=1).map(move |dy| [x + dx, y + dy]))
    }

    #[test]
    fn follows_known_corridor_and_reserves_endpoints() {
        let mut nav = Navigator::default();
        let a = Arena {
            mice: vec![mouse("a", [0, 0], 5), mouse("b", [0, 1], 5)],
            cells: vec![[0, 0], [0, 1], [1, 1], [2, 1], [3, 1], [3, 0]],
            moves: vec![MoveResult {
                action: "move".into(),
                completed: true,
                position: [3, 0],
                ..MoveResult::default()
            }],
            ..Arena::default()
        };
        let cmd = nav.decide(&a, GENES, 100);
        assert!(nav.exit.is_some());
        assert_eq!(cmd.mice[0].id, "b");
        assert_eq!(
            cmd.mice[0].path.as_deref(),
            Some(&[[1, 1], [2, 1], [3, 1], [3, 0]][..])
        );
        assert_ne!(
            cmd.mice[1].path.as_ref().and_then(|p| p.last()),
            Some(&[3, 0])
        );
    }

    #[test]
    fn tests_open_candidate_then_rejects_living_endpoints() {
        let mut nav = Navigator::default();
        let mut a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=7)
                .map(|x| [x, 0])
                .chain((5..=7).flat_map(|x| [[x, -1], [x, 1]]))
                .collect(),
            ..Arena::default()
        };
        nav.decide(&a, GENES, 100);
        assert_eq!(nav.probe.map(|key| nav.cells[key].pos), Some([6, 0]));
        a.turn_no += 1;
        a.mice[0].position = [6, 0];
        nav.decide(&a, GENES, 99);
        assert_eq!(nav.probe, None);
        assert_eq!(nav.exit, None);
    }

    #[test]
    fn reset_round_and_ignore_trap_death() {
        let mut nav = Navigator::default();
        let a = Arena {
            round_id: "one".into(),
            cells: vec![[0, 0], [2, 2]],
            mice: vec![mouse("a", [0, 0], 0)],
            moves: vec![MoveResult {
                action: "move".into(),
                completed: true,
                position: [2, 2],
                reason: "ball".into(),
                ..MoveResult::default()
            }],
            ..Arena::default()
        };
        nav.decide(&a, GENES, 100);
        assert!(nav.exit.is_none());
        nav.decide(
            &Arena {
                round_id: "two".into(),
                ..Arena::default()
            },
            GENES,
            100,
        );
        assert!(nav.nodes.is_empty());
    }

    #[test]
    fn fits_only_well_spread_visible_anchors() {
        assert_eq!(fit_center(&[[1, 1], [2, 2], [3, 3]]), None);
        assert_eq!(
            fit_center(&[[7, 5], [2, 10], [-3, 5], [2, 0]]),
            Some([2, 5])
        );
    }

    #[test]
    fn chooses_nearest_reachable_plaza_by_route_length() {
        let a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            // The route to [4, 3] goes around the end of a dividing wall.
            cells: (0..=17)
                .map(|x| [x, 0])
                .chain((4..=17).map(|x| [x, 2]))
                .chain([[17, 1]])
                .chain(plaza([4, 3]))
                .chain(plaza([9, 0]))
                .chain(plaza([50, 50]))
                .collect(),
            ..Arena::default()
        };
        let mut baseline = Navigator::default();
        baseline.decide(&a, GENES, 100);
        assert_eq!(baseline.probe_position(), Some([50, 50]));

        let mut nav = Navigator::default();
        nav.decide_variant(&a, GENES, 100, 1);
        assert_eq!(nav.probe_position(), Some([9, 0]));
    }

    #[test]
    fn holds_progressing_probe_then_changes_goal_after_stall() {
        let mut nav = Navigator::default();
        let mut a = Arena {
            round_id: "one".into(),
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=15).map(|x| [x, 0]).chain(plaza([14, 0])).collect(),
            ..Arena::default()
        };
        nav.decide_variant(&a, GENES, 100, 1);
        assert_eq!(nav.probe_position(), Some([14, 0]));

        a.turn_no = 5;
        a.mice[0].position = [1, 0];
        a.cells.extend(plaza([6, 0]));
        nav.decide_variant(&a, GENES, 95, 1);
        assert_eq!(nav.probe_position(), Some([14, 0]));

        a.turn_no += PROBE_PATIENCE;
        nav.decide_variant(&a, GENES, 80, 1);
        assert_eq!(nav.probe_position(), Some([6, 0]));
        assert!(nav.probe_retry.contains_key(&nav.nodes[&[14, 0]]));

        a.round_id = "two".into();
        a.turn_no = 0;
        a.cells.retain(|p| p[0] > 7 || p[1] == 0);
        nav.decide_variant(&a, GENES, 100, 1);
        assert_eq!(nav.probe_position(), Some([14, 0]));
        assert!(nav.probe_retry.is_empty());
    }

    #[test]
    fn abandons_probe_when_all_mice_lose_access() {
        let mut nav = Navigator::default();
        let mut a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=7).map(|x| [x, 0]).chain(plaza([6, 0])).collect(),
            ..Arena::default()
        };
        nav.decide_variant(&a, GENES, 100, 1);
        assert_eq!(nav.probe_position(), Some([6, 0]));

        a.turn_no = 1;
        a.mice[0].position = [30, 0];
        a.cells
            .extend((30..=37).map(|x| [x, 0]).chain(plaza([36, 0])));
        nav.decide_variant(&a, GENES, 99, 1);
        assert_eq!(nav.probe_position(), Some([36, 0]));
    }

    #[test]
    fn partial_plaza_requires_seven_known_cells_and_no_walls() {
        let mut a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=7)
                .map(|x| [x, 0])
                .chain(plaza([6, 0]).filter(|p| ![[5, -1], [7, 1]].contains(p)))
                .collect(),
            ..Arena::default()
        };
        let mut strict = Navigator::default();
        strict.decide_variant(&a, GENES, 100, 1);
        assert_eq!(strict.probe_position(), None);

        let mut partial = Navigator::default();
        partial.decide_variant(&a, GENES, 100, 2);
        assert_eq!(partial.probe_position(), Some([6, 0]));

        a.turn_no = 5;
        a.walls.push([5, -1]);
        partial.decide_variant(&a, GENES, 95, 2);
        assert_eq!(partial.probe_position(), None);

        a.walls.clear();
        a.cells.retain(|&p| p != [6, 1]);
        let mut too_little = Navigator::default();
        too_little.decide_variant(&a, GENES, 95, 2);
        assert_eq!(too_little.probe_position(), None);
    }

    #[test]
    fn prioritizes_complete_plaza_over_similarly_close_partial_one() {
        let a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=13)
                .map(|x| [x, 0])
                .chain(plaza([6, 0]).filter(|&p| p != [5, -1]))
                .chain(plaza([12, 0]))
                .collect(),
            ..Arena::default()
        };
        let mut nav = Navigator::default();
        nav.decide_variant(&a, GENES, 100, 2);
        assert_eq!(nav.probe_position(), Some([12, 0]));
    }

    #[test]
    fn branch_scouts_split_at_fork_and_retire_stalled_goals() {
        let cells: Vec<_> = (0..=4)
            .map(|x| [x, 0])
            .chain((-5..=5).filter(|&y| y != 0).map(|y| [4, y]))
            .collect();
        let mut walls = Vec::new();
        for &cell in &cells {
            walls.extend(
                DIRECTIONS
                    .into_iter()
                    .map(|d| add(cell, d))
                    .filter(|p| !cells.contains(p) && ![[4, -6], [4, 6]].contains(p)),
            );
        }
        let mut a = Arena {
            mice: vec![mouse("a", [0, 0], 0), mouse("b", [1, 0], 0)],
            cells,
            walls,
            ..Arena::default()
        };
        let mut nav = Navigator::default();
        let cmd = nav.decide_variant(&a, GENES, 100, 3);
        assert_eq!(nav.probe_position(), None);
        let goals: Vec<_> = nav.branches.iter().map(|branch| branch.goal).collect();
        assert_eq!(
            goals
                .iter()
                .map(|&key| nav.cells[key].pos)
                .collect::<Vec<_>>(),
            vec![[4, -5], [4, 5]]
        );
        assert_eq!(
            cmd.mice[0].path.as_ref().and_then(|path| path.last()),
            Some(&[4, -1])
        );
        assert_eq!(
            cmd.mice[1].path.as_ref().and_then(|path| path.last()),
            Some(&[4, 2])
        );

        a.turn_no = PROBE_PATIENCE;
        nav.decide_variant(&a, GENES, 88, 3);
        assert!(goals.iter().all(|goal| nav.branch_retry.contains_key(goal)));
        assert!(nav
            .branches
            .iter()
            .all(|branch| !goals.contains(&branch.goal)));
    }

    #[test]
    fn variants_keep_partial_probe_behavior_when_a_candidate_exists() {
        let a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=7)
                .map(|x| [x, 0])
                .chain(plaza([6, 0]).filter(|&p| p != [5, -1]))
                .collect(),
            ..Arena::default()
        };
        let mut base = Navigator::default();
        let baseline = serde_json::to_value(base.decide_variant(&a, GENES, 100, 2).mice).unwrap();
        for variant in [3, 4] {
            let mut nav = Navigator::default();
            let cmd = nav.decide_variant(&a, GENES, 100, variant);
            assert_eq!(nav.probe_position(), Some([6, 0]));
            assert_eq!(serde_json::to_value(cmd.mice).unwrap(), baseline);
        }
    }

    #[test]
    fn turnover_collects_on_route_and_ignores_distant_loot() {
        let mut a = Arena {
            mice: vec![
                mouse("a", [0, 0], 0),
                mouse("b", [-20, 0], 0),
                mouse("c", [-30, 0], 0),
                mouse("d", [-40, 0], 0),
            ],
            cells: (0..=8)
                .map(|x| [x, 0])
                .chain((1..=8).map(|y| [1, y]))
                .collect(),
            coins: vec![
                crate::api::Pile {
                    position: [3, 0],
                    amount: Some(3),
                },
                crate::api::Pile {
                    position: [1, 3],
                    amount: Some(5),
                },
                crate::api::Pile {
                    position: [1, 8],
                    amount: Some(8),
                },
            ],
            moves: vec![MoveResult {
                action: "move".into(),
                completed: true,
                position: [8, 0],
                ..MoveResult::default()
            }],
            ..Arena::default()
        };
        let mut nav = Navigator::default();
        let cmd = nav.decide_variant(&a, GENES, 100, 4);
        assert_eq!(cmd.mice[0].id, "a");
        assert_eq!(
            cmd.mice[0].path.as_ref().and_then(|path| path.last()),
            Some(&[3, 0])
        );

        a.turn_no += 1;
        a.mice[0].position = [3, 0];
        a.mice[0].pocket.coins = 3;
        a.coins.remove(0);
        a.moves.clear();
        let cmd = nav.decide_variant(&a, GENES, 99, 4);
        assert_eq!(
            cmd.mice[0].path.as_ref().and_then(|path| path.last()),
            Some(&[8, 0])
        );
    }

    #[test]
    fn turnover_sends_last_mice_home_even_with_nearby_loot() {
        let a = Arena {
            mice: vec![mouse("a", [0, 0], 0)],
            cells: (0..=8).map(|x| [x, 0]).collect(),
            coins: vec![crate::api::Pile {
                position: [3, 0],
                amount: Some(5),
            }],
            moves: vec![MoveResult {
                action: "move".into(),
                completed: true,
                position: [8, 0],
                ..MoveResult::default()
            }],
            ..Arena::default()
        };
        let mut nav = Navigator::default();
        let cmd = nav.decide_variant(&a, GENES, 100, 4);
        assert_eq!(
            cmd.mice[0].path.as_ref().and_then(|path| path.last()),
            Some(&[5, 0])
        );
    }
}

pub mod tactics;
