//! A turn in place resolves before the hits of this turn. An ordinary
//! move changes facing too late. Keep the 2.4 wounded guard separate.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_survival24::clear,
    model::Dir,
};
use std::collections::HashSet;

pub(crate) fn pivot(
    a: &Arena,
    m: &MouseDto,
    cells: &HashSet<P2>,
    busy: &HashSet<P2>,
) -> Option<Dir> {
    if m.dash_cooldown == 0 || m.hp <= 50 || m.immunity_turns > 0 || m.equipment.armor > 0 {
        return None;
    }
    let facing = Dir::parse(&m.facing)?;
    let open = |p| cells.contains(&p) && !busy.contains(&p);
    let mut incoming = [false; 4];
    for e in &a.enemy {
        if e.dash_cooldown != 0 {
            continue;
        }
        let Some(dir) = Dir::parse(&e.facing) else {
            continue;
        };
        // Same heading means the same landing. At most one attacker fits.
        if incoming[dir as usize] {
            continue;
        }
        let (dx, dy) = dir.delta();
        let x = m.position[0] - e.position[0];
        let y = m.position[1] - e.position[1];
        let reach = 8 + 3 * i32::from(e.pocket.cheese > 0) + 2 * i32::from(e.equipment.boots > 0);
        let stop = [m.position[0] - dx, m.position[1] - dy];
        if x * dx + y * dy < 0
            || (x - dx).abs() + (y - dy).abs() > reach
            || (stop != e.position && !open(stop))
            || !clear(e.position, m.position, open)
        {
            continue;
        }
        incoming[dir as usize] = true;
    }
    // Relative to 30 side damage per direction, a rear hit adds 20 and
    // a frontal hit saves 10. The common term cancels in the comparison.
    let risk = |d: Dir| {
        20 * i32::from(incoming[d as usize]) - 10 * i32::from(incoming[d.opposite() as usize])
    };
    let best = Dir::ALL
        .into_iter()
        .min_by_key(|&d| (risk(d), d != facing.opposite()))?;
    (risk(facing) - risk(best) >= 20).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(x: i32, face: &str, cd: u32) -> MouseDto {
        MouseDto {
            hp: 100,
            facing: face.into(),
            position: [x, 0],
            dash_cooldown: cd,
            ..Default::default()
        }
    }

    fn pick(me: &MouseDto, enemy: Vec<MouseDto>, wall: Option<i32>) -> Option<Dir> {
        let cells = (-12..=12)
            .filter(|x| Some(*x) != wall)
            .map(|x| [x, 0])
            .collect();
        let busy = enemy
            .iter()
            .map(|e| e.position)
            .chain([me.position])
            .collect();
        pivot(
            &Arena {
                enemy,
                ..Default::default()
            },
            me,
            &cells,
            &busy,
        )
    }

    #[test]
    fn turns_only_when_unprotected_and_cooling_above_half_health() {
        let mut me = mouse(0, "right", 1);
        let test = |m: &MouseDto| pick(m, vec![mouse(-3, "right", 0)], None);
        assert_eq!(test(&me), Some(Dir::Left));
        me.hp = 50;
        assert_eq!(test(&me), None);
        me.hp = 51;
        assert_eq!(test(&me), Some(Dir::Left));
        me.immunity_turns = 1;
        assert_eq!(test(&me), None);
        me.immunity_turns = 0;
        me.equipment.armor = 1;
        assert_eq!(test(&me), None);
        me.equipment.armor = 0;
        me.dash_cooldown = 0;
        assert_eq!(test(&me), None);
    }

    #[test]
    fn no_turn_for_blocked_or_out_of_range_attack_or_small_net_gain() {
        let m = mouse(0, "right", 2);
        let rear = mouse(-4, "right", 0);
        assert_eq!(pick(&m, vec![rear.clone()], Some(-2)), None);
        assert_eq!(pick(&m, vec![mouse(-1, "right", 0)], None), Some(Dir::Left));
        assert_eq!(pick(&m, vec![mouse(-2, "right", 1)], None), None);
        assert_eq!(pick(&m, vec![mouse(-10, "right", 0)], None), None);
        let mut boosted = mouse(-10, "right", 0);
        boosted.pocket.cheese = 1;
        assert_eq!(pick(&m, vec![boosted], None), Some(Dir::Left));
        // Facing sideways would save just 10 against opposite attacks.
        assert_eq!(pick(&m, vec![rear, mouse(4, "left", 0)], None), None);
    }
}
