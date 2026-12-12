use super::*;

/// Direction is inferred only between consecutive visible observations.
/// Two different loaded enemies must agree on the same corridor and direction.
#[derive(Default)]
pub struct CourierTrail {
    nav: Navigator,
    last: HashMap<String, (u32, P2)>,
    pub(super) votes: HashMap<(P2, P2), HashMap<String, u32>>,
    pub(super) tried: HashMap<(P2, P2), u32>,
}
impl CourierTrail {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.nav.round.as_ref() != Some(&a.round_id) {
            *self = Self::default();
        }
        let mut cmd = self.nav.decide_variant(a, GENES, remaining, 2);
        let n = &self.nav;
        if n.exit.is_some() || a.mice.is_empty() {
            return cmd;
        }
        self.last
            .retain(|_, (t, _)| t.saturating_add(1) >= a.turn_no);
        self.votes.retain(|_, v| {
            v.retain(|_, t| t.saturating_add(12) >= a.turn_no);
            !v.is_empty()
        });
        self.tried.retain(|_, until| *until > a.turn_no);
        for e in &a.enemy {
            if e.pocket.coins < 2 {
                continue;
            }
            if let Some((turn, p)) = self.last.insert(e.id.clone(), (a.turn_no, e.position)) {
                let d = [e.position[0] - p[0], e.position[1] - p[1]];
                let len = distance(p, e.position);
                if turn.checked_add(1) != Some(a.turn_no)
                    || (d[0] == 0) == (d[1] == 0)
                    || len > e.speed as i32
                {
                    continue;
                }
                let dir = [d[0].signum(), d[1].signum()];
                // Only infer a segment if all intermediate cells are observed floor.
                let segment: Vec<_> = (1..=len)
                    .map(|k| add(p, [dir[0] * k, dir[1] * k]))
                    .collect();
                if segment.iter().all(|p| n.nodes.contains_key(p)) {
                    for p in segment {
                        self.votes
                            .entry((p, dir))
                            .or_default()
                            .insert(e.id.clone(), a.turn_no);
                    }
                }
            }
        }
        let hints: Vec<_> = self
            .votes
            .iter()
            .filter(|(k, v)| v.len() >= 2 && !self.tried.contains_key(k))
            .collect();
        if hints.is_empty() {
            return cmd;
        }
        let balls = n.ball_routes(a);
        let mut best = None;
        for m in a.mice.iter().filter(|m| m.hp > 50 && m.pocket.coins == 0) {
            let tree = paths(n, n.nodes[&m.position], m.speed * 3, |i| {
                !unsafe_cell(n, i, a.turn_no, &balls)
            });
            for &(&(p, d), votes) in &hints {
                let mut goal = p;
                for _ in 0..3 {
                    let next = add(goal, d);
                    if !n.nodes.contains_key(&next) {
                        break;
                    }
                    goal = next;
                }
                let j = n.nodes[&goal];
                if n.cells[j].last_end.is_some()
                    || !tree.contains_key(&j)
                    || j == n.nodes[&m.position]
                {
                    continue;
                }
                let mut route = path(n, &tree, j);
                route.truncate(m.speed as usize);
                let Some(&end) = route.last() else { continue };
                if a.enemy.iter().any(|e| e.position == end)
                    || a.mice.iter().any(|x| {
                        x.id != m.id && (x.position == end || endpoint(a, &cmd, &x.id) == end)
                    })
                {
                    continue;
                }
                let rank = (votes.len(), Reverse(tree[&j].1), goal, d, Reverse(&m.id));
                if best.as_ref().is_none_or(|(b, _, _)| rank > *b) {
                    best = Some((rank, route, (p, d)))
                }
            }
        }
        if let Some(((_, _, _, _, Reverse(id)), route, key)) = best {
            if route.last().is_some_and(|p| distance(*p, key.0) <= 3) {
                self.tried.insert(key, a.turn_no + 12);
            }
            replace(&mut self.nav, &mut cmd, id, walk(id, route));
        }
        cmd
    }
}
