use super::*;

#[derive(Default)]
pub struct Customs {
    nav: Navigator,
    pub(super) watched: Option<(String, u32)>,
    pub(super) rest_until: u32,
}
#[derive(Default)]
pub struct HitAndLoot(Customs);
impl HitAndLoot {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        self.0.plan(a, remaining, false)
    }
}
impl Customs {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        self.plan(a, remaining, true)
    }
    fn plan(&mut self, a: &Arena, remaining: u32, at_exit: bool) -> TeamCmd {
        if self.nav.round.as_ref() != Some(&a.round_id) || a.mice.is_empty() {
            self.watched = None;
            self.rest_until = 0;
        }
        let mut cmd = self.nav.decide_variant(a, GENES, remaining, 2);
        let n = &self.nav;
        let exit = n.exit.unwrap_or(NONE);
        if at_exit && exit == NONE {
            return cmd;
        }
        if remaining <= 3 || a.enemy.is_empty() {
            self.watched = None;
            return cmd;
        }
        let turn = a.turn_no;
        let rules = Params::default();
        let balls = n.ball_routes(a);
        let home = |p: P2| n.nodes.get(&p).map_or(FAR, |&i| field_at(&n.home, i));
        let traffic: Vec<_> = a
            .enemy
            .iter()
            .filter(|e| {
                e.pocket.coins >= 2 && e.immunity_turns == 0 && (!at_exit || home(e.position) <= 10)
            })
            .collect();
        if traffic.is_empty() {
            self.watched = None;
            return cmd;
        }
        // Never divert a laden courier, a mouse healing, or one collecting a visible reward.
        let free: Vec<_> = a
            .mice
            .iter()
            .filter(|m| {
                let end = endpoint(a, &cmd, &m.id);
                let c = &n.cells[n.nodes[&end]];
                m.pocket.coins == 0
                    && m.hp > 50
                    && (!at_exit || home(m.position) <= 14)
                    && c.coins == 0
                    && !c.bag
                    && !balls.contains(&n.nodes[&m.position])
            })
            .collect();
        let crowd = |p: P2, who: &str| {
            a.mice
                .iter()
                .any(|m| m.id != who && (m.position == p || endpoint(a, &cmd, &m.id) == p))
        };
        let mut best = None;
        for &e in &traffic {
            if e.hp <= 0 || e.equipment.armor > 0 || e.pocket.cheese > 0 {
                continue;
            }
            let Some(enemy_dir) = Dir::parse(&e.facing) else {
                continue;
            };
            let Some(&target) = n.nodes.get(&e.position) else {
                continue;
            };
            if exit != NONE
                && field_at(&n.home, target) as u32 > remaining.saturating_sub(1).saturating_mul(7)
            {
                continue;
            }
            for &m in &free {
                if m.dash_cooldown != 0
                    || !e.seen_by.as_ref().is_some_and(|seen| seen.contains(&m.id))
                {
                    continue;
                }
                let Some(dir) = Dir::parse(&m.facing) else {
                    continue;
                };
                let damage = if dir == enemy_dir {
                    rules.dmg_back
                } else if dir == enemy_dir.opposite() {
                    rules.dmg_front
                } else {
                    rules.dmg_side
                };
                if e.hp > damage {
                    continue;
                }
                let (dx, dy) = dir.delta();
                let stop = [e.position[0] - dx, e.position[1] - dy];
                let Some(&end) = n.nodes.get(&stop) else {
                    continue;
                };
                if end == exit || crowd(stop, &m.id) || a.enemy.iter().any(|x| x.position == stop) {
                    continue;
                }
                let range =
                    rules.dash_range + usize::from(m.equipment.boots != 0) * rules.boots_bonus;
                let tree = paths(n, n.nodes[&m.position], range as u32, |i| {
                    i != target && i != exit && !unsafe_cell(n, i, turn, &balls)
                });
                let Some(&(_, steps)) = tree.get(&end) else {
                    continue;
                };
                for &c in &free {
                    if c.id == m.id
                        || (exit != NONE
                            && field_at(&n.home, target) as u32
                                > remaining.saturating_sub(1).saturating_mul(c.speed))
                        || crowd(e.position, &c.id)
                    {
                        continue;
                    }
                    let ct = paths(n, n.nodes[&c.position], c.speed, |i| {
                        i != exit && !unsafe_cell(n, i, turn, &balls)
                    });
                    let Some(&(_, walked)) = ct.get(&target) else {
                        continue;
                    };
                    let rank = (
                        e.pocket.coins.min(5 + 2 * c.equipment.belt),
                        e.hp <= rules.dmg_front,
                        Reverse(steps + walked),
                        Reverse((&m.id, &c.id, &e.id)),
                    );
                    if best.as_ref().is_none_or(|(b, _, _)| rank > *b) {
                        let mut dash = path(n, &tree, end);
                        dash.push(e.position);
                        best = Some((rank, dash, path(n, &ct, target)));
                    }
                }
            }
        }
        if let Some(((_, _, _, Reverse((guard, collector, target))), dash, collect)) = best {
            let mut order = walk(guard, dash);
            order.target = Some(target.clone());
            replace(&mut self.nav, &mut cmd, guard, order);
            replace(&mut self.nav, &mut cmd, collector, walk(collector, collect));
            self.watched = None;
            return cmd;
        }
        if !at_exit {
            return cmd;
        }
        // Face approaching cargo from beside the exit for up to four turns.
        // Leave the exit free and resume normal work if the watch fails.
        if self
            .watched
            .as_ref()
            .is_some_and(|(_, start)| turn.saturating_sub(*start) >= 4)
        {
            self.watched = None;
            self.rest_until = turn + 8;
        }
        if turn < self.rest_until || remaining <= 12 || a.mice.len() < 3 {
            return cmd;
        }
        let Some(m) = free
            .iter()
            .copied()
            .filter(|m| {
                (1..=4).contains(&home(m.position))
                    && !crowd(m.position, &m.id)
                    && self.watched.as_ref().is_none_or(|(id, _)| id == &m.id)
            })
            .min_by_key(|m| (home(m.position), &m.id))
        else {
            self.watched = None;
            return cmd;
        };
        let e = traffic
            .iter()
            .min_by_key(|e| (distance(m.position, e.position), &e.id))
            .unwrap();
        let [dx, dy] = [e.position[0] - m.position[0], e.position[1] - m.position[1]];
        let dir = if dx.abs() >= dy.abs() {
            if dx > 0 {
                "right"
            } else {
                "left"
            }
        } else if dy > 0 {
            "down"
        } else {
            "up"
        };
        self.watched.get_or_insert((m.id.clone(), turn));
        replace(
            &mut self.nav,
            &mut cmd,
            &m.id,
            MouseCmd {
                id: m.id.clone(),
                facing: Some(dir.into()),
                ..Default::default()
            },
        );
        cmd
    }
}
