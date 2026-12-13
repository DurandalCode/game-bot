//! Estimate whether a target is likely to stay through the dash phase.
//! This is a ranking hint, never a substitute for validating our own dash.
use crate::{
    api::{Arena, MouseDto, P2},
    hunt::route,
    model::Dir,
    params::Params,
};
use std::collections::HashSet;

pub(crate) fn safe_target(a: &Arena, e: &MouseDto, busy: &HashSet<P2>) -> bool {
    if e.dash_cooldown != 0 {
        return true;
    }
    let Some(facing) = Dir::parse(&e.facing) else {
        return false;
    };
    let p = Params::default();
    let range = if e.pocket.cheese >= p.dash_boost_cost {
        p.dash_boosted_range
    } else {
        p.dash_range
    } + if e.equipment.boots > 0 { p.boots_bonus } else { 0 };
    let (dx, dy) = facing.delta();
    let mut floor = None;
    // The enemy chooses simultaneously. Protected mice are unattractive
    // targets at decision time, even if a later dash strips protection.
    for m in a.mice.iter().filter(|m| m.immunity_turns == 0) {
        let [x, y] = m.position;
        if (x - e.position[0]) * dx + (y - e.position[1]) * dy < 0 {
            continue;
        }
        let end = [x - dx, y - dy];
        if end != e.position && busy.contains(&end) {
            continue;
        }
        let d = end[0].abs_diff(e.position[0]) + end[1].abs_diff(e.position[1]);
        if d as usize > range {
            continue;
        }
        let cells = floor.get_or_insert_with(|| a.cells.iter().copied().collect());
        if route(cells, e.position, end, m.position, range).is_some() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(x: i32) -> (Arena, MouseDto) {
        let a = Arena {
            mice: vec![MouseDto {
                position: [x, 1],
                hp: 100,
                ..Default::default()
            }],
            cells: (0..=16).flat_map(|x| (0..=2).map(move |y| [x, y])).collect(),
            ..Default::default()
        };
        let e = MouseDto {
            position: [2, 1],
            facing: "right".into(),
            hp: 100,
            ..Default::default()
        };
        (a, e)
    }

    #[test]
    fn checks_all_exposed_mice_and_cooldown() {
        let (mut a, mut e) = scene(5);
        let busy = HashSet::new();
        assert!(!safe_target(&a, &e, &busy));
        a.mice[0].immunity_turns = 1;
        assert!(safe_target(&a, &e, &busy));
        // Adjacent enemy can attack without leaving its own cell.
        a.mice.push(MouseDto {
            position: [3, 1],
            hp: 100,
            ..Default::default()
        });
        let busy = HashSet::from([e.position]);
        assert!(!safe_target(&a, &e, &busy));
        e.dash_cooldown = 1;
        assert!(safe_target(&a, &e, &busy));
    }

    #[test]
    fn requires_a_reachable_free_landing_in_the_forward_half_plane() {
        let (mut a, e) = scene(1);
        let busy = HashSet::new();
        assert!(safe_target(&a, &e, &busy));
        a.mice[0].position = [2, 2];
        assert!(!safe_target(&a, &e, &busy));
        assert!(safe_target(&a, &e, &HashSet::from([[1, 2]])));
        a.cells.retain(|p| *p != [1, 2]);
        assert!(safe_target(&a, &e, &busy));
    }

    #[test]
    fn includes_boots_and_boost_in_reply_range() {
        let (a, mut e) = scene(16);
        let busy = HashSet::new();
        assert!(safe_target(&a, &e, &busy));
        e.pocket.cheese = 1;
        assert!(safe_target(&a, &e, &busy));
        e.equipment.boots = 1;
        assert!(!safe_target(&a, &e, &busy));
    }
}
