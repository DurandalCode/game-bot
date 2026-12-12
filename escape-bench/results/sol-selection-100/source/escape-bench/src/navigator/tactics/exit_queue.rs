use super::*;

#[derive(Default)]
pub struct ExitQueue {
    nav: Navigator,
}
impl ExitQueue {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        let mut cmd = self.nav.decide_variant(a, GENES, remaining, 2);
        let Some(exit) = self.nav.exit else {
            return cmd;
        };
        let balls = self.nav.ball_routes(a);
        let mut arrivals = vec![];
        for m in &a.mice {
            let at = self.nav.nodes[&m.position];
            let d = field_at(&self.nav.home, at) as u32;
            let order = cmd.mice.iter().find(|c| c.id == m.id).unwrap();
            let eta = d.div_ceil(m.speed.max(1)).max(1);
            if eta <= 3
                && (m.pocket.coins > 0 || endpoint(a, &cmd, &m.id) == self.nav.cells[exit].pos)
                && order.heal.is_none()
                && m.speed > 0
            {
                arrivals.push((eta, Reverse(m.pocket.coins), m.hp, &m.id, m));
            }
        }
        if arrivals.len() < 2 {
            return cmd;
        }
        arrivals.sort_by_key(|e| (e.0, e.1, e.2, e.3));
        // Reserve one arrival per turn. Others may pick up a coin if the assigned slot remains reachable.
        let original_cmd = cmd.clone();
        let mut slot = 0;
        for (eta, _, _, _, m) in arrivals {
            slot = eta.max(slot + 1);
            let n = &self.nav;
            let at = n.nodes[&m.position];
            let tree = paths(n, at, m.speed, |i| !unsafe_cell(n, i, a.turn_no, &balls));
            let original = endpoint(a, &cmd, &m.id);
            let mut best = None;
            for (&j, &(_, steps)) in &tree {
                let cell = &n.cells[j];
                if cell.spawn
                    || unsafe_cell(n, j, a.turn_no, &balls)
                    || a.enemy.iter().any(|x| x.position == cell.pos)
                {
                    continue;
                }
                if j == exit && slot != 1 {
                    continue;
                }
                if a.mice.iter().any(|x| {
                    x.id != m.id && (x.position == cell.pos || endpoint(a, &cmd, &x.id) == cell.pos)
                }) {
                    // A loaded mouse with priority may take the exit reserved by another queue member.
                    if j != exit
                        || slot != 1
                        || a.mice.iter().any(|x| {
                            x.id != m.id
                                && endpoint(a, &cmd, &x.id) == cell.pos
                                && (x.speed == 0
                                    || cmd.mice.iter().any(|o| o.id == x.id && o.heal.is_some()))
                        })
                    {
                        continue;
                    }
                }
                let d = field_at(&n.home, j) as u32;
                let on_time = d.div_ceil(m.speed) <= slot.saturating_sub(1);
                let coins = cell
                    .coins
                    .min((5 + 2 * m.equipment.belt).saturating_sub(m.pocket.coins));
                let rank = (
                    j == exit,
                    on_time,
                    coins,
                    Reverse(d),
                    original == cell.pos,
                    Reverse(steps),
                    cell.pos,
                );
                if best.as_ref().is_none_or(|(b, _)| rank > *b) {
                    best = Some((rank, j))
                }
            }
            if let Some((_, j)) = best {
                let route = path(n, &tree, j);
                replace(&mut self.nav, &mut cmd, &m.id, walk(&m.id, route));
            }
        }
        // The first slot may preempt a lower-priority baseline route. Roll back
        // the whole schedule if a queue member could not find a free alternative.
        let mut ends = HashSet::new();
        if a.mice
            .iter()
            .any(|m| !ends.insert(endpoint(a, &cmd, &m.id)))
        {
            for order in &original_cmd.mice {
                replace(&mut self.nav, &mut cmd, &order.id, order.clone());
            }
        }
        cmd
    }
}
