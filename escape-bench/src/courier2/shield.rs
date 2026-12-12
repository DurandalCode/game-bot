//! A loaded mouse can rejoin its route anywhere along the next four moves.
//! Search only actual team crossings. Guesses about the maze do not certify
//! a floor tile, and an observed trap is never part of the protected prefix.
use super::*;
use std::collections::VecDeque;

impl Courier2 {
    pub(super) fn shield(&self, m: &MouseDto, now: u32, path: &mut Vec<P2>) {
        let speed = m.speed.max(1) as usize;
        let exposed = |&p: &P2| !self.cells[self.idx(p)].crossed;
        if m.pocket.coins == 0 || m.equipment.cap > 0 || !path.iter().take(speed).any(exposed) {
            return;
        }
        let center = self.center();
        let lower = m.position[0].abs_diff(center[0]) + m.position[1].abs_diff(center[1]);
        if self.supply_remaining <= lower.div_ceil(m.speed.max(1)) + 4 {
            return;
        }
        let start = self.idx(m.position);
        let prefix = path.len().min(4 * speed);
        let budget = if m.hp <= 50 || m.pocket.coins >= 4 {
            speed
        } else {
            speed / 2
        };
        let mut queue = VecDeque::from([start]);
        let mut tree = HashMap::from([(start, (0usize, start))]);
        let w = self.stride;
        while let Some(i) = queue.pop_front() {
            let d = tree[&i].0;
            if d >= prefix + budget || self.pos(i) == center {
                continue;
            }
            for j in [i - w, i + 1, i + w, i - 1] {
                let c = self.cells[j];
                // depth is populated by the current mouse's legal BFS.
                if c.depth == 0 || !c.crossed || c.terrain != PASSAGE || c.hatch != 0 {
                    continue;
                }
                if d < speed && self.balls.incoming(self.pos(j)) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = tree.entry(j) {
                    slot.insert((d + 1, i));
                    queue.push_back(j);
                }
            }
        }
        let mut best = None;
        let mut saved = 0;
        for (k, &p) in path.iter().take(prefix).enumerate() {
            saved += usize::from(exposed(&p));
            let i = self.idx(p);
            let Some(&(length, _)) = tree.get(&i) else {
                continue;
            };
            let extra = length.saturating_sub(k + 1);
            // Do not pay a full turn just to avoid one unchecked cell.
            if saved == 0 || extra > budget || extra >= 3 * saved || length == 0 {
                continue;
            }
            let key = (3 * saved - extra, k + 1, i);
            best = Some(best.map_or(key, |v| key.max(v)));
        }
        let Some((_, join, mut i)) = best else { return };
        let mut route = Vec::new();
        while i != start {
            route.push(self.pos(i));
            i = tree[&i].1;
        }
        route.reverse();
        route.extend_from_slice(&path[join..]);
        // The extra distance could miss an earlier cooldown window.
        if route.iter().take(speed).any(|&p| self.expires(p, now)) {
            return;
        }
        *path = route;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shield_rejoins_beyond_nine_steps_but_never_certifies_an_old_trap() {
        let mut bot = Courier2 {
            supply_remaining: 100,
            ..Default::default()
        };
        bot.init(&Arena::default(), [51; 2]);
        let mut m = MouseDto {
            position: [1, 5],
            hp: 50,
            speed: 8,
            ..Default::default()
        };
        m.pocket.coins = 6;
        let direct: Vec<_> = (2..=15).map(|x| [x, 5]).collect();
        let mut tested: Vec<_> = (1..=13).map(|x| [x, 6]).collect();
        tested.extend_from_slice(&direct[11..]);
        for &p in &tested {
            let i = bot.idx(p);
            bot.cells[i] = Cell {
                terrain: PASSAGE,
                crossed: true,
                depth: 2,
                ..Default::default()
            };
        }
        let choose = |bot: &Courier2| {
            let mut path = direct.clone();
            bot.shield(&m, 20, &mut path);
            path
        };
        assert_eq!(choose(&bot), tested);
        let trap = bot.idx([9, 6]);
        bot.cells[trap].hatch = 19;
        assert_eq!(choose(&bot), direct);
        bot.cells[trap].hatch = 0;
        bot.cells[trap].crossed = false;
        assert_eq!(choose(&bot), direct);
        bot.cells[trap].crossed = true;
        bot.supply_remaining = 4;
        assert_eq!(choose(&bot), direct);
    }
}
