//! Take nearby coins without changing the long-range exploration objective.
use super::*;

impl Courier2 {
    // At the end of this turn, can we be holding a coin within three steps
    // of the planned waypoint? Use the same movement graph as route(). A
    // return costs no more than three steps on this graph, even around walls.
    // Future collisions, moving traps and unobserved hatches are still unknown.
    pub(super) fn harvest(&self, m: &MouseDto, now: u32, path: &mut Vec<P2>) {
        if m.hp <= 50 || m.pocket.coins >= 7 || self.supply_remaining <= 6 {
            return;
        }
        let prefix = &path[..path.len().min(m.speed as usize)];
        let Some(&waypoint) = prefix.last() else {
            return;
        };
        if prefix.iter().any(|&p| {
            let c = self.cells[self.idx(p)];
            p == self.center() || (!c.busy && self.value(c.loot, m) > 0)
        }) {
            return;
        }
        let risk = prefix
            .iter()
            .filter(|&&p| !self.cells[self.idx(p)].crossed)
            .count();
        let mut best = None;
        for &i in &self.queue {
            let c = self.cells[i];
            if u32::from(c.depth) > m.speed.saturating_add(1) {
                break;
            }
            if c.depth <= 1
                || c.loot & COIN == 0
                || c.terrain != PASSAGE
                || c.busy
                || usize::from(c.risk) > risk
            {
                continue;
            }
            let p = self.pos(i);
            if self.expires(p, now) || self.balls.unsafe_end(m, p) {
                continue;
            }
            // At distance <= 3 at least one of the shortest paths must
            // stay inside the current BFS; do not jump across a thin wall.
            let distance = p[0].abs_diff(waypoint[0]) + p[1].abs_diff(waypoint[1]);
            if distance > 3 || !self.can_rejoin(p, waypoint, now) {
                continue;
            }
            let mut j = i;
            let mut valid = true;
            while self.cells[j].depth > 1 {
                let q = self.pos(j);
                if q == self.center()
                    || self.balls.incoming(q)
                    || (j != i && self.value(self.cells[j].loot, m) > 0)
                {
                    valid = false;
                    break;
                }
                j = self.cells[j].prev as usize;
            }
            if valid {
                let key = (distance, c.risk, c.depth, i);
                best = Some(best.map_or(key, |v| key.min(v)));
            }
        }
        if let Some((_, _, _, mut i)) = best {
            path.clear();
            while self.cells[i].depth > 1 {
                path.push(self.pos(i));
                i = self.cells[i].prev as usize;
            }
            path.reverse();
        }
    }

    fn can_rejoin(&self, p: P2, goal: P2, now: u32) -> bool {
        if p == goal {
            return true;
        }
        for axis in 0..2 {
            if p[axis] == goal[axis] {
                continue;
            }
            let mut q = p;
            q[axis] += (goal[axis] - p[axis]).signum();
            let c = self.cells[self.idx(q)];
            if c.depth > 0
                && (c.terrain == PASSAGE || q == goal)
                && q != self.center()
                && !self.expires(q, now)
                && !self.balls.incoming(q)
                && self.can_rejoin(q, goal, now)
            {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harvest_keeps_the_exit_and_checks_walls_deadline_and_pocket() {
        let mut bot = Courier2 {
            supply_remaining: 30,
            ..Default::default()
        };
        bot.init(&Arena::default(), [51; 2]);
        let mut m = MouseDto {
            hp: 100,
            speed: 8,
            position: [1, 10],
            ..Default::default()
        };
        let route: Vec<P2> = (2..=10).map(|x| [x, 10]).collect();
        let coin = [8, 11];
        let mut prev = bot.idx(m.position);
        bot.cells[prev].depth = 1;
        bot.cells[prev].terrain = PASSAGE;
        for p in route.iter().copied().chain([coin]) {
            if p == coin {
                prev = bot.idx([8, 10]);
            }
            let i = bot.idx(p);
            bot.cells[i] = Cell {
                depth: bot.cells[prev].depth + 1,
                prev: prev as u32,
                terrain: PASSAGE,
                loot: if p == coin { COIN } else { 0 },
                ..Default::default()
            };
            prev = i;
        }
        let i = bot.idx(coin);
        bot.queue.push(i);
        let choose = |bot: &Courier2, m: &MouseDto| {
            let mut path = route.clone();
            bot.harvest(m, 1, &mut path);
            path
        };
        let mut expected = route[..7].to_vec();
        expected.push(coin);
        assert_eq!(choose(&bot, &m), expected);
        bot.cells[i].busy = true;
        assert_eq!(choose(&bot, &m), route);
        bot.cells[i].busy = false;
        m.pocket.coins = 7;
        assert_eq!(choose(&bot, &m), route);
        m.pocket.coins = 1;
        bot.supply_remaining = 6;
        assert_eq!(choose(&bot, &m), route);
        bot.supply_remaining = 30;
        assert!(!bot.can_rejoin(coin, [10, 11], 1));
        let mut exit_path = vec![bot.center()];
        bot.harvest(&m, 1, &mut exit_path);
        assert_eq!(exit_path, vec![bot.center()]);
    }
}
