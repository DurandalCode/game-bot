//! Give laden mice first choice of the corridor and the single exit tile,
//! then use spare stops along the planned paths to fill the rest of the squad.
use crate::{
    api::{Arena, MouseDto, P2},
    courier2::Courier2,
    engine::TeamCmd,
};
use std::cmp::Reverse;

#[derive(Default)]
pub struct Caravan {
    planner: Courier2,
}

fn priority(a: &Arena, m: &MouseDto, q: P2) -> u8 {
    let capacity = 7 + 2 * u32::from(m.equipment.belt > 0);
    if m.pocket.coins < capacity
        && (a.coins.iter().any(|p| p.position == q)
            || a.bags.iter().any(|b| b.position == q && b.coins > 0))
    {
        3
    } else if m.pocket.cheese < 2 && a.cheese.iter().any(|p| p.position == q) {
        2
    } else if (m.equipment.cap == 0 && a.caps.contains(&q))
        || (m.equipment.boots == 0 && a.boots.contains(&q))
    {
        1
    } else {
        0
    }
}

impl Caravan {
    pub fn decide(&mut self, a: &Arena, size: P2, remaining: u32) -> TeamCmd {
        if remaining == 0
            || size.iter().any(|v| !(3..=2048).contains(v))
            || a.mice
                .iter()
                .any(|m| (0..2).any(|i| !(0..size[i]).contains(&m.position[i])))
        {
            return TeamCmd::default();
        }
        let center = size.map(|v| v / 2);
        let mut frame = a.clone();
        frame.mice.sort_by_key(|m| {
            let distance = m.position[0].abs_diff(center[0]) + m.position[1].abs_diff(center[1]);
            (Reverse(m.pocket.coins), distance)
        });
        let mut cmd = self.planner.decide(&frame, size);
        if remaining <= 1 {
            return cmd;
        }
        // Keep both starts and planned endpoints occupied, even when shortening
        // another path. A teammate may pass through a stop, never finish there.
        let mut reserved = a
            .mice
            .iter()
            .chain(&a.enemy)
            .map(|m| m.position)
            .collect::<Vec<_>>();
        reserved.extend(
            cmd.mice
                .iter()
                .filter_map(|c| c.path.as_ref()?.last().copied()),
        );
        for order in &mut cmd.mice {
            let Some(path) = order.path.as_mut() else {
                continue;
            };
            let Some(m) = frame.mice.iter().find(|m| m.id == order.id) else {
                continue;
            };
            if path.last() == Some(&center) && m.pocket.coins > 0 {
                continue;
            }
            // Items are picked up only at turn end. Among equally useful
            // stops, travel as far as possible. Courier2 ignores movement
            // feedback whose requested length differs from its stored plan.
            let stop = path
                .iter()
                .enumerate()
                .filter(|(_, q)| !reserved.contains(q))
                .map(|(i, &q)| (priority(a, m, q), i))
                .filter(|&(value, _)| value > 0)
                .max();
            if let Some((_, i)) = stop {
                reserved.push(path[i]);
                path.truncate(i + 1);
            }
        }
        cmd
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Pile;
    fn frame() -> Arena {
        Arena {
            round_id: "caravan".into(),
            turn_no: 1,
            mice: vec![MouseDto {
                id: "m".into(),
                position: [1, 5],
                facing: "right".into(),
                speed: 5,
                hp: 100,
                ..Default::default()
            }],
            cells: (1..=5).map(|x| [x, 5]).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn loaded_mouse_does_not_skip_the_exit_for_extra_loot() {
        let mut a = frame();
        a.mice[0].pocket.coins = 4;
        a.coins.push(Pile::at(3, 5));
        let cmd = Caravan::default().decide(&a, [11; 2], 100);
        assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&[5, 5]));
    }

    #[test]
    fn an_empty_mouse_stops_for_visible_coins_before_the_exit() {
        let mut a = frame();
        a.coins.push(Pile::at(3, 5));
        let cmd = Caravan::default().decide(&a, [11; 2], 100);
        assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&[3, 5]));
    }

    #[test]
    fn loaded_mouse_reserves_exit_before_the_empty_one() {
        let mut a = frame();
        let mut loaded = a.mice[0].clone();
        loaded.id = "carrier".into();
        loaded.position = [5, 4];
        loaded.pocket.coins = 7;
        a.mice.push(loaded);
        a.cells.push([5, 4]);
        let cmd = Caravan::default().decide(&a, [11; 2], 100);
        let exits = cmd
            .mice
            .iter()
            .filter(|o| o.path.as_ref().and_then(|p| p.last()) == Some(&[5, 5]))
            .collect::<Vec<_>>();
        assert_eq!(exits.len(), 1);
        assert_eq!(exits[0].id, "carrier");
    }
}
