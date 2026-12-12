//! Spread entry into previously untested paths across consecutive turns.
//! Never certify a step just because an ally proposed it.
use super::*;
use std::cmp::Reverse;
use std::collections::HashSet;

impl Courier2 {
    pub(super) fn separate(&mut self, a: &Arena, cmd: &mut TeamCmd) {
        let mut mice: Vec<_> = a.mice.iter().collect();
        mice.sort_by_key(|m| {
            (
                m.equipment.cap == 0,
                m.pocket.coins,
                Reverse(m.hp),
                self.radius(m.position),
                &m.id,
            )
        });
        let mut ends: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
        ends.extend(self.orders.values().filter_map(|path| path.last().copied()));
        let mut probed = HashSet::new();
        let previous = std::mem::take(&mut self.held);
        for m in mice {
            let Some(base) = self.orders.get(&m.id) else {
                continue;
            };
            let mut n = base.len();
            let lower =
                m.position[0].abs_diff(self.center()[0]) + m.position[1].abs_diff(self.center()[1]);
            if m.equipment.cap == 0
                && !previous.contains(&m.id)
                && self.supply_remaining > lower.div_ceil(m.speed.max(1)) + 10
                && self.radius(m.position) < self.center()[0] - 20
                && !base.contains(&self.center())
            {
                if let Some(i) = base.iter().position(|q| probed.contains(q)) {
                    // Hold a vulnerable follower short of the scout's
                    // unverified route. Full-health empty scouts keep moving.
                    if m.hp <= 75 || m.pocket.coins > 0 {
                        let mut cut = i;
                        while cut > 0 {
                            let q = base[cut - 1];
                            if !ends.contains(&q)
                                && !self.balls.unsafe_end(m, q)
                                && !self.expires(q, a.turn_no)
                            {
                                break;
                            }
                            cut -= 1;
                        }
                        if cut > 0
                            || (!self.balls.incoming(m.position)
                                && !self.balls.unsafe_end(m, m.position)
                                && !self.expires(m.position, a.turn_no)
                                && !self.orders.values().any(|v| v.last() == Some(&m.position)))
                        {
                            n = cut;
                        }
                    }
                }
            }
            for &q in &base[..n] {
                let c = self.cells[self.idx(q)];
                if !c.crossed && c.hatch == 0 {
                    probed.insert(q);
                }
            }
            if n == base.len() {
                continue;
            }
            self.held.insert(m.id.clone());
            if n == 0 {
                cmd.mice.retain(|c| c.id != m.id);
                self.orders.remove(&m.id);
            } else {
                ends.insert(base[n - 1]);
                self.orders.get_mut(&m.id).unwrap().truncate(n);
                let path = cmd
                    .mice
                    .iter_mut()
                    .find(|c| c.id == m.id)
                    .unwrap()
                    .path
                    .as_mut()
                    .unwrap();
                path.truncate(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vulnerable_followers_get_one_turn_but_keep_moving_when_tried() {
        let a = Arena {
            round_id: "one".into(),
            turn_no: 1,
            mice: (0..2)
                .map(|i| MouseDto {
                    id: i.to_string(),
                    hp: if i == 0 { 100 } else { 50 },
                    position: [35 - i, 50],
                    speed: 8,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        for tested in [false, true] {
            let mut b = Courier2::default();
            b.init(&a, [101; 2]);
            b.supply_remaining = 300;
            let make = || TeamCmd {
                mice: a
                    .mice
                    .iter()
                    .map(|m| MouseCmd {
                        id: m.id.clone(),
                        path: Some((1..=8).map(|d| [m.position[0] + d, 50]).collect()),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            for x in 35..=43 {
                let q = b.idx([x, 50]);
                b.cells[q].crossed = tested;
            }
            for turn in 1..=2 {
                let mut cmd = make();
                b.orders = cmd
                    .mice
                    .iter()
                    .map(|m| (m.id.clone(), m.path.clone().unwrap()))
                    .collect();
                b.separate(&a, &mut cmd);
                assert_eq!(cmd.mice.len(), if tested || turn == 2 { 2 } else { 1 });
                assert_eq!(cmd.mice[0].id, "0");
                assert_eq!(cmd.mice[0].path.as_ref().unwrap().len(), 8);
                assert_eq!(b.orders.len(), cmd.mice.len());
            }
        }
    }
}
