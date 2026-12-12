//! Observation-only banking policy with a price for delaying the next expedition.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    engine::TeamCmd,
    navigator::Navigator,
};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

const BASELINE: [i32; 6] = [4, 1, 10, 3, 0, 6];
const DIRECTIONS: [P2; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
const FACINGS: [&str; 4] = ["up", "right", "down", "left"];
const UNKNOWN: usize = usize::MAX;
const UNREACHABLE: u32 = u32::MAX;

#[derive(Default)]
pub struct Policy {
    navigator: Navigator,
    round: Option<String>,
    nodes: HashMap<P2, usize>,
    cells: Vec<Cell>,
    walls: HashSet<P2>,
    previous_paths: HashMap<String, Vec<P2>>,
    previous_positions: HashMap<String, P2>,
    previous_coins: HashMap<String, u32>,
    targets: HashMap<String, usize>,
    exit: Option<usize>,
    expedition: Option<Expedition>,
    next_trip_rate: u32,
}

struct Expedition {
    started: u32,
    banked: u32,
    known_exit_at_start: bool,
}

struct Cell {
    position: P2,
    edges: [usize; 4],
    spawn: bool,
    supply: Supply,
    trap: Option<(u32, bool)>,
    empty_bag_until: u32,
}

#[derive(Default)]
struct Supply {
    coins: u32,
    cheese: bool,
    boots: bool,
}

#[derive(Clone, Copy)]
struct Step {
    cell: usize,
    distance: u32,
    risk: u32,
    parent: usize,
}

enum Search {
    FromMouse,
    ToGoal,
}

fn shift([x, y]: P2, [dx, dy]: P2) -> P2 {
    [x + dx, y + dy]
}

fn coin_capacity(mouse: &MouseDto) -> u32 {
    5 + 2 * u32::from(mouse.equipment.belt > 0)
}

impl Policy {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                next_trip_rate: 5,
                ..Self::default()
            };
        }
        self.observe(a);
        let mut command = if let Some(exit) = self.exit.filter(|_| !a.mice.is_empty()) {
            self.bank(a, remaining, exit)
        } else {
            self.navigator.decide_variant(a, BASELINE, remaining, 2)
        };
        // Keep only commands for the present expedition.
        command
            .mice
            .retain(|c| self.previous_coins.contains_key(&c.id));
        self.previous_paths = command
            .mice
            .iter()
            .filter_map(|c| c.path.as_ref().map(|path| (c.id.clone(), path.clone())))
            .collect();
        command
    }

    fn observe(&mut self, a: &Arena) {
        self.walls.extend(a.walls.iter().copied());
        for &position in &a.cells {
            let node = self.insert(position);
            self.cells[node].supply = Supply::default();
        }
        for pile in &a.coins {
            let [x, y] = pile.position;
            let amount = pile.amount_or_one();
            let node = self.insert([x, y]);
            self.cells[node].supply.coins = amount;
        }
        for bag in &a.bags {
            let node = self.insert(bag.position);
            let cell = &mut self.cells[node];
            let supply = &mut cell.supply;
            // A position-only bag can have cargo or equipment.
            let opaque = bag.coins == 0
                && bag.cheese == 0
                && bag.armor == 0
                && bag.belt == 0
                && bag.boots == 0
                && bag.cap.is_none();
            if opaque
                && a.mice.iter().any(|m| {
                    m.position == bag.position
                        && self.previous_paths.get(&m.id).and_then(|path| path.last())
                            == Some(&bag.position)
                        && self.previous_coins.get(&m.id) == Some(&m.pocket.coins)
                        && m.pocket.coins < coin_capacity(m)
                })
            {
                cell.empty_bag_until = a.turn_no.saturating_add(24);
            }
            let estimate = u32::from(opaque && a.turn_no >= cell.empty_bag_until);
            supply.coins = supply.coins.saturating_add(bag.coins.max(estimate));
            supply.cheese |= bag.cheese > 0;
            supply.boots |= bag.boots > 0;
        }
        for pile in &a.cheese {
            let [x, y] = pile.position;
            let amount = pile.amount_or_one();
            let node = self.insert([x, y]);
            self.cells[node].supply.cheese |= amount > 0;
        }
        for &position in &a.boots {
            let node = self.insert(position);
            self.cells[node].supply.boots = true;
        }
        for event in &a.trap_events {
            if event.kind == "hatch" {
                let node = self.insert(event.position);
                self.cells[node].trap = Some((a.turn_no.saturating_sub(1), true));
            }
        }
        for result in &a.moves {
            if result.reason == "teleport" {
                // The event position is where the mouse landed. The traversed
                // prefix identifies the trap cell.
                let source = if let Some(index) = result.steps.checked_sub(1) {
                    self.previous_paths
                        .get(&result.mouse_id)
                        .and_then(|path| path.get(index as usize))
                } else {
                    self.previous_positions.get(&result.mouse_id)
                };
                if let Some(&position) = source {
                    let node = self.insert(position);
                    self.cells[node].trap = Some((a.turn_no.saturating_sub(1), false));
                }
            }
            if result.reason == "spawn" {
                let blocked = self
                    .previous_paths
                    .get(&result.mouse_id)
                    .and_then(|path| path.get(result.steps as usize));
                if let Some(&node) = blocked.and_then(|position| self.nodes.get(position)) {
                    self.cells[node].spawn = true;
                }
            }
            if !result.alive
                && result.completed
                && result.reason.is_empty()
                && matches!(result.action.as_str(), "move" | "dash")
            {
                self.exit = Some(self.insert(result.position));
                if let Some(coins) = self.previous_coins.remove(&result.mouse_id) {
                    if let Some(trip) = &mut self.expedition {
                        trip.banked += 1 + 15 * coins;
                    }
                }
            }
        }
        let spawned = !a.mice.is_empty() && self.expedition.is_none();
        if spawned {
            self.expedition = Some(Expedition {
                started: a.turn_no,
                banked: 0,
                known_exit_at_start: self.exit.is_some(),
            });
        } else if a.mice.is_empty() {
            if let Some(trip) = self.expedition.take() {
                if trip.known_exit_at_start {
                    let duration = a.turn_no.saturating_sub(trip.started).saturating_add(5);
                    let rate = (trip.banked / duration).clamp(3, 12);
                    self.next_trip_rate = (2 * self.next_trip_rate + rate + 1) / 3;
                }
            }
        }
        self.previous_coins.clear();
        self.previous_positions.clear();
        for mouse in &a.mice {
            let node = self.insert(mouse.position);
            if spawned && Some(node) != self.exit {
                self.cells[node].spawn = true;
            }
            self.previous_coins
                .insert(mouse.id.clone(), mouse.pocket.coins);
            self.previous_positions
                .insert(mouse.id.clone(), mouse.position);
        }
        self.targets
            .retain(|id, _| self.previous_coins.contains_key(id));
    }

    fn insert(&mut self, position: P2) -> usize {
        if let Some(&node) = self.nodes.get(&position) {
            return node;
        }
        let node = self.cells.len();
        let mut edges = [UNKNOWN; 4];
        for (dir, delta) in DIRECTIONS.into_iter().enumerate() {
            if let Some(&neighbor) = self.nodes.get(&shift(position, delta)) {
                edges[dir] = neighbor;
                self.cells[neighbor].edges[(dir + 2) % 4] = node;
            }
        }
        self.nodes.insert(position, node);
        self.cells.push(Cell {
            position,
            edges,
            spawn: false,
            supply: Supply::default(),
            trap: None,
            empty_bag_until: 0,
        });
        node
    }

    fn passable(&self, from: usize, to: usize) -> bool {
        self.exit != Some(from)
            && !self.walls.contains(&self.cells[to].position)
            && (self.cells[from].spawn || !self.cells[to].spawn)
    }

    fn trap_cost(&self, node: usize) -> u32 {
        match self.cells[node].trap {
            Some((_, true)) => 8,
            Some((_, false)) => 10,
            None => 0,
        }
    }

    fn field(&self, start: usize, limit: u32, kind: Search) -> Vec<u32> {
        let mut distance = vec![UNREACHABLE; self.cells.len()];
        distance[start] = 0;
        let mut queue = BinaryHeap::from([Reverse((0, start))]);
        while let Some(Reverse((cost, at))) = queue.pop() {
            if cost != distance[at] {
                continue;
            }
            for next in self.cells[at].edges.into_iter().filter(|&n| n != UNKNOWN) {
                let (from, to) = match kind {
                    Search::FromMouse => (at, next),
                    Search::ToGoal => (next, at),
                };
                if !self.passable(from, to) {
                    continue;
                }
                let candidate = cost + 1 + self.trap_cost(to);
                if candidate <= limit && candidate < distance[next] {
                    distance[next] = candidate;
                    queue.push(Reverse((candidate, next)));
                }
            }
        }
        distance
    }

    fn bank(&mut self, a: &Arena, remaining: u32, exit: usize) -> TeamCmd {
        let home = self.field(exit, UNREACHABLE, Search::ToGoal);
        let balls = self.ball_routes(a);
        let slowest = a
            .mice
            .iter()
            .filter_map(|m| {
                let len = home[self.nodes[&m.position]];
                (len != UNREACHABLE).then(|| len.div_ceil(m.speed.max(1)))
            })
            .max()
            .unwrap_or(0);
        let mut order: Vec<_> = a.mice.iter().collect();
        order.sort_unstable_by_key(|m| {
            (
                Reverse(m.pocket.coins),
                home[self.nodes[&m.position]],
                m.id.as_str(),
            )
        });
        // Use the scout's frontier behavior when there is no continuous observed route.
        let mut fallback: HashMap<_, _> = if order
            .iter()
            .any(|m| home[self.nodes[&m.position]] == UNREACHABLE)
        {
            self.navigator
                .decide_variant(a, BASELINE, remaining, 2)
                .mice
                .into_iter()
                .map(|c| (c.id.clone(), c))
                .collect()
        } else {
            HashMap::new()
        };

        let mut occupied: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
        let mut claimed = HashSet::new();
        let stock: Vec<_> = self
            .cells
            .iter()
            .enumerate()
            .filter(|(node, cell)| {
                home[*node] != UNREACHABLE
                    && !cell.spawn
                    && (cell.supply.coins > 0 || cell.supply.boots || cell.supply.cheese)
            })
            .map(|(node, _)| node)
            .collect();
        let mut team = TeamCmd::default();
        for m in order {
            let start = self.nodes[&m.position];
            occupied.remove(&m.position);
            let mut action = MouseCmd {
                id: m.id.clone(),
                ..MouseCmd::default()
            };
            if home[start] == UNREACHABLE {
                if let Some(mut scout) = fallback.remove(&m.id) {
                    if let Some(path) = &mut scout.path {
                        while path.last().is_some_and(|p| occupied.contains(p)) {
                            path.pop();
                        }
                        if path.is_empty() {
                            scout.path = None;
                        }
                    }
                    action = scout;
                }
            } else if m.hp <= 50
                && m.pocket.cheese > 0
                && !balls.contains(&start)
                && self.immediate_risk(start, a.turn_no, &balls) == 0
                && (remaining > home[start].div_ceil(m.speed.max(1)) || m.hp <= 25)
            {
                action.heal = Some(1);
            } else {
                let goal =
                    self.waypoint(m, start, exit, &home, &stock, &claimed, slowest, remaining);
                if goal != exit {
                    claimed.insert(goal);
                }
                self.targets.insert(m.id.clone(), goal);
                let local_field;
                let guide = if goal == exit {
                    &home
                } else {
                    local_field =
                        self.field(goal, home[start] + 30 * m.speed.max(1), Search::ToGoal);
                    &local_field
                };
                action.path = self.path(m, start, goal, guide, &occupied, &balls, a.turn_no);
            }
            if let Some(end) = action.path.as_ref().and_then(|path| path.last()) {
                occupied.insert(*end);
            } else {
                occupied.insert(m.position);
            }
            team.mice.push(action);
        }
        team
    }

    #[allow(clippy::too_many_arguments)]
    fn waypoint(
        &self,
        m: &MouseDto,
        start: usize,
        exit: usize,
        home: &[u32],
        stock: &[usize],
        claimed: &HashSet<usize>,
        slowest: u32,
        remaining: u32,
    ) -> usize {
        let speed = m.speed.max(1);
        let direct = home[start].div_ceil(speed);
        let headroom = coin_capacity(m).saturating_sub(m.pocket.coins);
        let boots_worth = remaining > direct + 16 && m.equipment.boots == 0;
        let cheese_worth = m.hp <= 75 && m.pocket.cheese == 0;
        if remaining <= direct
            || stock.is_empty()
            || (headroom == 0 && !boots_worth && !cheese_worth)
        {
            return exit;
        }
        let max_detour = remaining.saturating_sub(direct + 1).min(20);
        let outbound = self.field(
            start,
            speed.saturating_mul(direct + max_detour),
            Search::FromMouse,
        );
        let rate = i64::from(self.next_trip_rate);
        let rounds_again = remaining > slowest.max(direct) + 5 + 2 * direct.clamp(8, 24);
        stock
            .iter()
            .copied()
            .filter(|&node| {
                node != start
                    && node != exit
                    && outbound[node] != UNREACHABLE
                    && !claimed.contains(&node)
            })
            .filter_map(|node| {
                let supply = &self.cells[node].supply;
                let coins = supply.coins.min(headroom);
                let item_value = 22 * i64::from(supply.boots && boots_worth)
                    + 12 * i64::from(supply.cheese && cheese_worth);
                if coins == 0 && item_value == 0 {
                    return None;
                }
                // A pickup consumes a movement endpoint. Rounding each leg separately
                // makes an on-route pile correctly compete with an uninterrupted sprint.
                let turns = outbound[node].div_ceil(speed) + home[node].div_ceil(speed);
                if turns > remaining || turns > direct + max_detour + 1 {
                    return None;
                }
                let extra = turns.saturating_sub(direct);
                let bottleneck = turns.saturating_sub(slowest.max(direct));
                let turnover = if rounds_again {
                    rate * i64::from(bottleneck)
                } else {
                    0
                };
                let slack = remaining - turns;
                let deadline =
                    i64::from(2u32.saturating_sub(slack)) * if m.pocket.coins > 0 { 8 } else { 3 };
                let travel = i64::from(extra) * if rounds_again { 2 } else { 1 };
                let commitment = i64::from(self.targets.get(&m.id) == Some(&node)) * 3;
                let value = 15 * i64::from(coins) + item_value + commitment
                    - travel
                    - turnover
                    - deadline
                    - i64::from(outbound[node].div_ceil(speed));
                (value > 0).then_some((value, Reverse(turns), self.cells[node].position, node))
            })
            .max()
            .map_or(exit, |(_, _, _, node)| node)
    }

    fn ball_routes(&self, a: &Arena) -> HashSet<usize> {
        let mut danger = HashSet::new();
        for ball in a.traps.iter().filter(|b| b.active && b.kind == "ball") {
            let Some(&node) = self.nodes.get(&ball.position) else {
                continue;
            };
            danger.insert(node);
            let Some(mut dir) = FACINGS.iter().position(|&f| f == ball.facing) else {
                continue;
            };
            let mut at = node;
            for _ in 0..crate::params::Params::default().ball_speed {
                let blocked = |next: usize| {
                    next != UNKNOWN
                        && (self.cells[next].spawn
                            || Some(next) == self.exit
                            || self.walls.contains(&self.cells[next].position))
                };
                let mut next = self.cells[at].edges[dir];
                if blocked(next)
                    || self
                        .walls
                        .contains(&shift(self.cells[at].position, DIRECTIONS[dir]))
                {
                    dir = (dir + 2) % 4;
                    next = self.cells[at].edges[dir];
                }
                if next == UNKNOWN || blocked(next) {
                    break;
                }
                danger.insert(next);
                at = next;
            }
        }
        danger
    }

    fn immediate_risk(&self, node: usize, turn: u32, balls: &HashSet<usize>) -> u32 {
        let trap = self.cells[node]
            .trap
            .filter(|(fired, _)| turn.saturating_sub(*fired) >= 6);
        u32::from(balls.contains(&node)) * 75
            + trap.map_or(0, |(_, hatch)| if hatch { 50 } else { 24 })
    }

    #[allow(clippy::too_many_arguments)]
    fn path(
        &self,
        m: &MouseDto,
        start: usize,
        goal: usize,
        guide: &[u32],
        occupied: &HashSet<P2>,
        balls: &HashSet<usize>,
        turn: u32,
    ) -> Option<Vec<P2>> {
        let mut steps = vec![Step {
            cell: start,
            distance: 0,
            risk: 0,
            parent: 0,
        }];
        let mut work = VecDeque::from([0]);
        let mut seen = HashMap::from([(start, 0usize)]);
        let mut best = (
            if self.immediate_risk(start, turn, balls) > 0 {
                -400
            } else {
                0
            },
            0,
            0,
        );
        while let Some(index) = work.pop_front() {
            let step = steps[index];
            if seen[&step.cell] != index {
                continue;
            }
            if step.distance > 0 && !occupied.contains(&self.cells[step.cell].position) {
                let progress = i64::from(guide[start]) - i64::from(guide[step.cell]);
                let value =
                    20 * progress + i64::from(step.distance) + 70 * i64::from(step.cell == goal)
                        - 2 * i64::from(step.risk);
                let rank = (value, step.distance, index);
                if rank > best {
                    best = rank;
                }
            }
            if step.distance >= m.speed || step.cell == goal {
                continue;
            }
            for next in self.cells[step.cell]
                .edges
                .into_iter()
                .filter(|&n| n != UNKNOWN)
            {
                if guide[next] == UNREACHABLE || !self.passable(step.cell, next) {
                    continue;
                }
                let mut risk = self.immediate_risk(next, turn, balls);
                if m.equipment.cap > 0 && risk >= 50 {
                    risk = risk.div_ceil(2);
                }
                if m.equipment.cap == 0 && risk >= 50 && risk >= m.hp.max(1) as u32 {
                    risk += 500;
                }
                let proposal = Step {
                    cell: next,
                    distance: step.distance + 1,
                    risk: step.risk + risk,
                    parent: index,
                };
                if seen.get(&next).is_some_and(|&old| {
                    let old = steps[old];
                    (old.risk, old.distance) <= (proposal.risk, proposal.distance)
                }) {
                    continue;
                }
                seen.insert(next, steps.len());
                work.push_back(steps.len());
                steps.push(proposal);
            }
        }
        let mut index = best.2;
        if index == 0 {
            return None;
        }
        let mut path = Vec::new();
        while index != 0 {
            path.push(self.cells[steps[index].cell].position);
            index = steps[index].parent;
        }
        path.reverse();
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MoveResult, Pocket};

    fn mouse(id: &str, position: P2, coins: u32) -> MouseDto {
        MouseDto {
            id: id.into(),
            position,
            hp: 100,
            speed: 5,
            pocket: Pocket { coins, cheese: 0 },
            ..MouseDto::default()
        }
    }

    fn corridor(mice: Vec<MouseDto>) -> Arena {
        Arena {
            round_id: "relay".into(),
            cells: (0..=10).map(|x| [x, 0]).collect(),
            mice,
            moves: vec![MoveResult {
                action: "move".into(),
                completed: true,
                position: [10, 0],
                ..MoveResult::default()
            }],
            ..Arena::default()
        }
    }

    fn endpoint(command: &TeamCmd, id: &str) -> Option<P2> {
        command
            .mice
            .iter()
            .find(|action| action.id == id)
            .and_then(|action| action.path.as_ref())
            .and_then(|path| path.last().copied())
    }

    #[test]
    fn pre_exit_matches_v2() {
        let mut a = corridor(vec![mouse("a", [0, 0], 0), mouse("b", [1, 0], 0)]);
        a.moves.clear();
        let mut baseline = Navigator::default();
        let mut relay = Policy::default();
        assert_eq!(
            relay.decide(&a, 100).mice,
            baseline.decide_variant(&a, BASELINE, 100, 2).mice
        );
    }

    #[test]
    fn last_courier_banks_via_an_on_route_pickup() {
        let mut a = corridor(vec![mouse("a", [0, 0], 2)]);
        a.coins = vec![crate::api::Pile {
            position: [5, 0],
            amount: Some(3),
        }];
        let mut policy = Policy::default();
        assert_eq!(endpoint(&policy.decide(&a, 100), "a"), Some([5, 0]));

        a.turn_no = 1;
        a.mice[0] = mouse("a", [5, 0], 5);
        a.coins.clear();
        a.moves.clear();
        assert_eq!(endpoint(&policy.decide(&a, 99), "a"), Some([10, 0]));
    }

    #[test]
    fn last_courier_skips_pickup_past_the_deadline() {
        let mut a = corridor(vec![mouse("a", [5, 0], 2)]);
        a.cells.extend((1..=4).map(|y| [6, y]));
        a.coins = vec![crate::api::Pile {
            position: [6, 4],
            amount: Some(5),
        }];
        assert_eq!(
            endpoint(&Policy::default().decide(&a, 1), "a"),
            Some([10, 0])
        );
    }

    #[test]
    fn turnover_price_can_outweigh_a_small_distant_pile() {
        let mut a = corridor(vec![mouse("a", [5, 0], 4)]);
        a.cells.extend((1..=10).map(|y| [6, y]));
        a.coins = vec![crate::api::Pile {
            position: [6, 10],
            amount: Some(1),
        }];
        assert_eq!(
            endpoint(&Policy::default().decide(&a, 100), "a"),
            Some([10, 0])
        );
        assert_eq!(
            endpoint(&Policy::default().decide(&a, 8), "a"),
            Some([6, 4])
        );
    }

    #[test]
    fn reserves_exit_for_the_loaded_mouse() {
        let a = corridor(vec![mouse("a", [5, 0], 5), mouse("b", [6, 0], 4)]);
        let command = Policy::default().decide(&a, 1);
        assert_eq!(endpoint(&command, "a"), Some([10, 0]));
        assert_eq!(endpoint(&command, "b"), Some([9, 0]));
    }
}
