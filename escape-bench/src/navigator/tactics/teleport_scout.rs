use super::*;

#[derive(Default)]
pub struct TeleportScout {
    nav: Navigator,
    // Observed firing location and estimated next available turn.
    pub(super) portals: HashMap<P2, u32>,
    pub(super) attempted: bool,
}
impl TeleportScout {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.nav.round.as_ref() != Some(&a.round_id) {
            self.portals.clear();
            self.attempted = false;
        }
        if a.mice.is_empty() {
            self.attempted = false;
        }
        for e in &a.trap_events {
            if e.kind == "teleport" {
                self.portals
                    .insert(e.position, a.turn_no.saturating_sub(1) + 6);
            }
        }
        let mut cmd = self.nav.decide_variant(a, GENES, remaining, 2);
        let n = &self.nav;
        if self.attempted
            || remaining <= 6
            || n.exit.is_some()
            || a.mice.is_empty()
            || self.portals.is_empty()
        {
            return cmd;
        }
        let balls = n.ball_routes(a);
        let mut best = None;
        for (&portal, &ready) in &self.portals {
            if ready > a.turn_no {
                continue;
            }
            let gate = n.nodes[&portal];
            if balls.contains(&gate) || a.enemy.iter().chain(&a.mice).any(|m| m.position == portal)
            {
                continue;
            }
            let eligible = |m: &MouseDto| {
                m.hp == 100
                    && m.pocket.coins == 0
                    && m.pocket.cheese == 0
                    && distance(m.position, portal) <= m.speed as i32
            };
            if !a.mice.iter().any(eligible) {
                continue;
            }
            // Look for an observed but unexplored frontier across a wall or a long detour.
            let nearby = paths(n, gate, 12, |_| true);
            let mut landing = 0;
            for dx in -10..=10 {
                for dy in -10..=10 {
                    if dx * dx + dy * dy > 100 {
                        continue;
                    }
                    if let Some(&j) = n.nodes.get(&add(portal, [dx, dy])) {
                        let c = &n.cells[j];
                        if !c.spawn
                            && c.unknown != 0
                            && c.last_end.is_none()
                            && !nearby.contains_key(&j)
                        {
                            landing += 1;
                        }
                    }
                }
            }
            if landing == 0 {
                continue;
            }
            for m in a.mice.iter().filter(|m| eligible(m)) {
                if cmd
                    .mice
                    .iter()
                    .any(|o| o.id != m.id && o.path.as_ref().is_some_and(|p| p.contains(&portal)))
                {
                    continue;
                }
                let tree = paths(n, n.nodes[&m.position], m.speed, |i| {
                    i == gate || !unsafe_cell(n, i, a.turn_no, &balls)
                });
                if let Some(&(_, cost)) = tree.get(&gate) {
                    let rank = (landing, Reverse(cost), Reverse(m.id.as_str()), portal);
                    if best.as_ref().is_none_or(|(b, _)| rank > *b) {
                        best = Some((rank, path(n, &tree, gate)));
                    }
                }
            }
        }
        if let Some(((_, _, Reverse(id), _), p)) = best {
            self.attempted = true;
            replace(&mut self.nav, &mut cmd, id, walk(id, p));
        }
        cmd
    }
}
