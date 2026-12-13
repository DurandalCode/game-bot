//! Preserve health away from the exit and fill pockets in the inner maze.
//! The planner only knows pile positions, not their concealed quantities.
use super::*;

impl Dispatch {
    pub(crate) fn long_run(self) -> bool {
        self.topup()
            || matches!(
                self,
                Self::Drive
                    | Self::Clinic
                    | Self::Basket
                    | Self::Column
                    | Self::Sustain
                    | Self::Prospect
                    | Self::Cove
                    | Self::Haven
            )
    }
    pub(super) fn clinic(self) -> bool {
        matches!(self, Self::Clinic | Self::Sustain)
    }
    pub(super) fn basket(self) -> bool {
        matches!(self, Self::Basket | Self::Sustain)
    }
    pub(super) fn column(self) -> bool {
        matches!(self, Self::Column | Self::Sustain)
    }
}

impl Courier2 {
    // When the next hatch could kill the runner, prefer the nearest safe
    // treatment over further exploration. An exit already in reach wins.
    pub(super) fn treatment(&self, m: &MouseDto, i: usize, d: u32) -> Option<u32> {
        let c = self.cells[i];
        if m.hp > 75
            || m.equipment.cap != 0
            || m.pocket.cheese != 0
            || c.loot & (CHEESE | CAP) == 0
            || c.terrain != PASSAGE
        {
            return None;
        }
        let cost = d + 2 * u32::from(c.risk);
        let budget = if m.hp <= 50 { 68 } else { 36 };
        let center = self.center();
        let lower_bound = self.pos(i)[0].abs_diff(center[0]) + self.pos(i)[1].abs_diff(center[1]);
        (cost <= budget && (d + lower_bound).div_ceil(m.speed.max(1)) + 4 < self.supply_remaining)
            .then_some(cost)
    }

    pub(super) fn inner_pickup(&self, m: &MouseDto, i: usize, base: i32) -> i32 {
        if m.hp <= 50 || m.pocket.coins >= 7 || self.radius(self.pos(i)) > self.center()[0] / 2 {
            return base;
        }
        let c = self.cells[i];
        if c.loot & COIN != 0 {
            base.max(if m.pocket.coins < 4 { 295 } else { 165 })
        } else if c.loot & BAG != 0 && !c.crossed {
            base.max(130)
        } else {
            base
        }
    }
}

impl Courier2 {
    // When the direct route and normal resupply both yield an empty exit,
    // try a nearby unexplored branch once per mouse. The return via the
    // current cell is known except for the single probe into fog.
    pub(super) fn prospect(&mut self, m: &MouseDto, now: u32, exit: usize) -> Option<usize> {
        let empty = m.pocket.coins == 0;
        if !empty
            && (!self.dispatch.is_some_and(Dispatch::topup) || m.pocket.coins > 3 || m.hp <= 50)
        {
            return None;
        }
        let speed = m.speed.max(1);
        let direct = u32::from(self.cells[exit].depth - 1).div_ceil(speed);
        if direct > 6 || self.supply_remaining <= direct + 4 {
            return None;
        }
        let budget = if empty { 10 } else { 4 };
        let until = self
            .search_until
            .entry(m.id.clone())
            .or_insert_with(|| now.saturating_add(budget));
        if now >= *until {
            return None;
        }
        let mut best = None;
        for &i in &self.queue {
            let item = self.cells[i];
            let d = u32::from(item.depth).saturating_sub(1);
            if item.busy
                || d == 0
                || d > 32
                || direct + 2 * d.div_ceil(speed) + 3 >= self.supply_remaining
            {
                continue;
            }
            let priority = if item.loot & COIN != 0 {
                0
            } else if empty && item.loot & BAG != 0 && !item.crossed {
                1
            } else if item.terrain == UNKNOWN {
                2
            } else {
                continue;
            };
            // A branch beyond the exit is unreachable without evacuating.
            let mut j = i;
            while j != exit && self.cells[j].depth > 1 {
                j = self.cells[j].prev as usize;
            }
            if j != exit {
                let key = (
                    priority,
                    d + u32::from(item.risk) + self.radius(self.pos(i)) as u32,
                    i,
                );
                best = Some(best.map_or(key, |v| key.min(v)));
            }
        }
        best.map(|(_, _, i)| i)
    }
}

impl Courier2 {
    // A ball may roll six cells along a straight corridor. Penalize end
    // positions exposed to unseen approaches, without stopping exploration.
    fn exposure(&self, p: P2) -> usize {
        let mut hidden = 0;
        for [dx, dy] in [[0, 1], [1, 0], [0, -1], [-1, 0]] {
            for step in 1..=6 {
                let q = [p[0] + step * dx, p[1] + step * dy];
                if !self.inside(q) || q == self.center() || self.cells[self.idx(q)].terrain >= WALL
                {
                    break;
                }
                hidden += usize::from(!self.balls.seen.contains(&q));
            }
        }
        hidden
    }

    pub(super) fn sheltered_stop(&self, m: &MouseDto, now: u32, path: &mut Vec<P2>) {
        if path.len() < 4 || self.supply_remaining <= 12 {
            return;
        }
        let end = path[path.len() - 1];
        let last = self.cells[self.idx(end)];
        if end == self.center() || last.terrain == UNKNOWN || self.value(last.loot, m) > 0 {
            return;
        }
        let mut best = (self.exposure(end), 0);
        for back in 1..=2 {
            if best.0 <= 3 * back {
                break;
            }
            let p = path[path.len() - 1 - back];
            let c = self.cells[self.idx(p)];
            if !c.busy && !self.expires(p, now) && !self.balls.unsafe_end(m, p) {
                best = best.min((self.exposure(p) + 3 * back, back));
            }
        }
        path.truncate(path.len() - best.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(strategy: Dispatch) -> (Courier2, MouseDto) {
        let mut bot = Courier2 {
            dispatch: Some(strategy),
            supply_remaining: 60,
            ..Default::default()
        };
        bot.init(&Arena::default(), [51; 2]);
        let m = MouseDto {
            id: "c".into(),
            position: [22, 25],
            hp: 100,
            speed: 8,
            ..Default::default()
        };
        (bot, m)
    }

    #[test]
    fn treatment_respects_deadline_risk_and_existing_protection() {
        let (mut bot, mut m) = setup(Dispatch::Clinic);
        let i = bot.idx([22, 23]);
        bot.cells[i].terrain = PASSAGE;
        bot.cells[i].loot = CHEESE;
        assert_eq!(bot.treatment(&m, i, 2), None);
        m.hp = 50;
        assert_eq!(bot.treatment(&m, i, 2), Some(2));
        bot.cells[i].risk = 24;
        assert_eq!(bot.treatment(&m, i, 24), None);
        bot.cells[i].risk = 0;
        m.equipment.cap = 1;
        assert_eq!(bot.treatment(&m, i, 2), None);
        m.equipment.cap = 0;
        m.pocket.cheese = 1;
        assert_eq!(bot.treatment(&m, i, 2), None);
        m.pocket.cheese = 0;
        bot.supply_remaining = 5;
        assert_eq!(bot.treatment(&m, i, 2), None);
    }

    #[test]
    fn inner_bonus_only_for_healthy_partial_loads() {
        let (mut bot, mut m) = setup(Dispatch::Sustain);
        let i = bot.idx([22, 23]);
        let rim = bot.idx([2, 23]);
        bot.cells[i].loot = COIN;
        bot.cells[rim].loot = COIN;
        assert_eq!(bot.dispatch_value(&m, rim, 65), 65);
        assert_eq!(bot.dispatch_value(&m, i, 65), 295);
        m.pocket.coins = 6;
        assert_eq!(bot.dispatch_value(&m, i, 38), 165);
        m.hp = 50;
        assert_eq!(bot.dispatch_value(&m, i, 38), 38);
        m.hp = 100;
        m.pocket.coins = 7;
        assert_eq!(bot.dispatch_value(&m, i, 0), 0);
    }

    #[test]
    fn prospect_never_searches_beyond_exit_or_restarts_timer() {
        let (mut bot, mut m) = setup(Dispatch::Prospect);
        let start = bot.idx(m.position);
        let exit = bot.idx(bot.center());
        let side = bot.idx([22, 24]);
        let beyond = bot.idx([26, 25]);
        bot.cells[start].depth = 1;
        bot.cells[side].depth = 2;
        bot.cells[side].prev = start as u32;
        bot.cells[exit].depth = 4;
        bot.cells[beyond].depth = 5;
        bot.cells[beyond].prev = exit as u32;
        bot.cells[beyond].loot = COIN;
        bot.queue.extend([side, beyond]);
        assert_eq!(bot.prospect(&m, 1, exit), Some(side));
        bot.cells[side].busy = true;
        assert_eq!(bot.prospect(&m, 2, exit), None);
        bot.cells[side].busy = false;
        assert_eq!(bot.prospect(&m, 11, exit), None);
        m.id = "d".into();
        m.pocket.coins = 2;
        assert_eq!(bot.prospect(&m, 12, exit), None);
        bot.dispatch = Some(Dispatch::Topup);
        assert_eq!(bot.prospect(&m, 12, exit), Some(side));
        assert_eq!(bot.prospect(&m, 16, exit), None);
        bot.supply_remaining = 4;
        m.id = "e".into();
        assert_eq!(bot.prospect(&m, 17, exit), None);
    }

    #[test]
    fn prefer_cover_only_when_the_endpoint_is_optional_and_the_alternative_is_free() {
        let (mut bot, mut m) = setup(Dispatch::Cove);
        m.hp = 50;
        m.pocket.coins = 4;
        let path = vec![[12, 12], [13, 12], [14, 12], [15, 12]];
        for &p in &path {
            let i = bot.idx(p);
            bot.cells[i].terrain = PASSAGE;
        }
        for p in [[14, 11], [14, 13]] {
            let i = bot.idx(p);
            bot.cells[i].terrain = WALL;
        }
        let stop = |bot: &Courier2| {
            let mut steps = path.clone();
            bot.sheltered_stop(&m, 1, &mut steps);
            *steps.last().unwrap()
        };
        assert_eq!(stop(&bot), [14, 12]);
        let cover = bot.idx([14, 12]);
        bot.cells[cover].busy = true;
        assert_eq!(stop(&bot), [15, 12]);
        bot.cells[cover].busy = false;
        let end = bot.idx([15, 12]);
        bot.cells[end].loot = COIN;
        assert_eq!(stop(&bot), [15, 12]);
        bot.cells[end].loot = 0;
        bot.cells[end].terrain = UNKNOWN;
        assert_eq!(stop(&bot), [15, 12]);
    }
}
