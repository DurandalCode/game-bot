use super::*;

#[derive(Default)]
pub struct ScoreRisk {
    nav: Navigator,
}
impl ScoreRisk {
    /// score is the team's own current round score, obtained separately from Arena.
    pub fn decide(&mut self, a: &Arena, remaining: u32, score: i64) -> TeamCmd {
        let mut cmd = self.nav.decide_variant(a, GENES, remaining, 2);
        let balls = self.nav.ball_routes(a);
        for m in &a.mice {
            let n = &self.nav;
            let at = n.nodes[&m.position];
            let home = field_at(&n.home, at);
            let stranded = remaining <= 3 && home as u32 > m.speed.saturating_mul(remaining);
            let loss_price = score.max(0) / 200 + i64::from(score.max(0) % 200 != 0);
            if loss_price == 0 && !stranded {
                continue;
            }
            let original = cmd.mice.iter().find(|c| c.id == m.id).unwrap();
            if original.heal.is_some() {
                continue;
            }
            let orig = original.path.as_deref().unwrap_or(&[]);
            let threat = |i: usize| {
                let cell = &n.cells[i];
                let enemy = a.enemy.iter().any(|e| {
                    e.dash_cooldown <= 1 && distance(e.position, cell.pos) <= e.speed as i32 + 3
                });
                let trap = cell.static_armed_at.is_some_and(|t| a.turn_no >= t);
                (if balls.contains(&i) && m.equipment.cap == 0 {
                    if m.hp <= 75 {
                        100
                    } else {
                        55
                    }
                } else {
                    0
                }) + (if trap && m.equipment.cap == 0 {
                    if m.hp <= 50 {
                        80
                    } else {
                        35
                    }
                } else {
                    0
                }) + (if enemy && m.immunity_turns == 0 && m.equipment.armor == 0 {
                    if m.hp <= 50 {
                        60
                    } else {
                        15
                    }
                } else {
                    0
                })
            };
            let orig_end = orig.last().map_or(at, |p| n.nodes[p]);
            let orig_risk = orig
                .iter()
                .map(|p| threat(n.nodes[p]))
                .chain([threat(orig_end)])
                .max()
                .unwrap_or(0);
            if orig_risk == 0 {
                continue;
            }
            let tree = paths(n, at, m.speed, |i| threat(i) < orig_risk);
            let mut best = None;
            let value = |j: usize, danger: i64| {
                let d = field_at(&n.home, j);
                let pickup = n.cells[j]
                    .coins
                    .min((5 + 2 * m.equipment.belt).saturating_sub(m.pocket.coins));
                let progress = if home < FAR && d < FAR {
                    (home - d).clamp(-8, 8)
                } else {
                    0
                };
                let reward = if stranded {
                    0
                } else {
                    15 * i64::from(pickup)
                        + i64::from(progress) * 2
                        + if Some(j) == n.exit {
                            i64::from(m.pocket.coins) * 15 + 1
                        } else {
                            0
                        }
                };
                reward * 100
                    - (loss_price + 15 * i64::from(m.pocket.coins) + if stranded { 15 } else { 0 })
                        * danger
            };
            for &j in tree.keys() {
                let cell = &n.cells[j];
                if cell.spawn
                    || a.mice.iter().any(|other| {
                        other.id != m.id
                            && (other.position == cell.pos
                                || endpoint(a, &cmd, &other.id) == cell.pos)
                    })
                {
                    continue;
                }
                let route = path(n, &tree, j);
                let risk = route
                    .iter()
                    .map(|p| threat(n.nodes[p]))
                    .chain([threat(j)])
                    .max()
                    .unwrap_or(0);
                if risk >= orig_risk {
                    continue;
                }
                let rank = (
                    value(j, risk),
                    Reverse(distance(cell.pos, n.cells[orig_end].pos)),
                    cell.pos,
                );
                if rank.0 > value(orig_end, orig_risk)
                    && best.as_ref().is_none_or(|(b, _)| rank > *b)
                {
                    best = Some((rank, route))
                }
            }
            if let Some((_, p)) = best {
                replace(&mut self.nav, &mut cmd, &m.id, walk(&m.id, p));
            }
        }
        cmd
    }
}
