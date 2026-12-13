//! Next-turn crossfire estimate from observed positions. Ordinary movement
//! happens after attacks, so this cannot avert a hit on the current turn.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_v21::exposure,
    model::Dir,
};
use std::collections::HashSet;

/// Require a clear segment through known floor. The moving mouse's origin
/// will be vacated. Walls and intervening mice can screen the destination.
pub(crate) fn clear(mut p: P2, q: P2, open: impl Fn(P2) -> bool) -> bool {
    let (x, y) = (q[0] - p[0], q[1] - p[1]);
    let (sx, sy) = (x.signum(), y.signum());
    let (nx, ny) = (x.abs(), y.abs());
    let (mut ix, mut iy) = (0, 0);
    while p != q {
        let dx = (2 * ix + 1) * ny;
        let dy = (2 * iy + 1) * nx;
        if dx == dy
            && [p[0] + sx, p[1] + sy] != q
            && !open([p[0] + sx, p[1]])
            && !open([p[0], p[1] + sy])
        {
            return false;
        }
        if dx <= dy {
            p[0] += sx;
            ix += 1;
        }
        if dy <= dx {
            p[1] += sy;
            iy += 1;
        }
        if p != q && !open(p) {
            return false;
        }
    }
    true
}

pub(crate) fn bonus(
    a: &Arena,
    m: &MouseDto,
    q: P2,
    prev: P2,
    cells: &HashSet<P2>,
    busy: &HashSet<P2>,
    avoid_chip: bool,
    guard_ready: bool,
) -> i32 {
    if a.enemy.is_empty() || m.immunity_turns > 1 || m.equipment.armor > 0 {
        return 0;
    }
    let old_guard = m.hp <= 50 && m.dash_cooldown > 0;
    let open = |p| p == m.position || (cells.contains(&p) && !busy.contains(&p));
    let step = (q[0] - prev[0], q[1] - prev[1]);
    let mut sides = 0u8;
    let mut damage = 0;
    for e in &a.enemy {
        if e.dash_cooldown > 1 {
            continue;
        }
        let Some(dir) = Dir::parse(&e.facing) else {
            continue;
        };
        // Two attackers with identical heading must occupy the same stop.
        let side = 1u8 << (dir as u8);
        if sides & side != 0 {
            continue;
        }
        let (dx, dy) = dir.delta();
        let x = q[0] - e.position[0];
        let y = q[1] - e.position[1];
        let reach = 8 + 3 * i32::from(e.pocket.cheese > 0) + 2 * i32::from(e.equipment.boots > 0);
        if x * dx + y * dy < 0 || (x - dx).abs() + (y - dy).abs() > reach {
            continue;
        }
        let stop = [q[0] - dx, q[1] - dy];
        if (stop != e.position && !open(stop)) || !clear(e.position, q, open) {
            continue;
        }
        sides |= side;
        damage += if step == (dx, dy) {
            50
        } else if step == (-dx, -dy) {
            20
        } else {
            30
        };
        if damage >= m.hp {
            // Existing 2.2 guard already penalizes individual lethal hits.
            // Keep the penalty smaller when a counter-dash will be ready.
            return match (old_guard, m.dash_cooldown > 1) {
                (true, true) => -450,
                (true, false) => -150,
                (false, true) => -900,
                (false, false) => -360,
            };
        }
    }
    // Optional 2.6 guard against a nonlethal hit before the dash recovers.
    if guard_ready && m.dash_cooldown <= 1 && damage > 0 {
        return -4 * damage.min(80);
    }
    if avoid_chip && m.dash_cooldown > 1 && damage > 0 {
        return -6 * damage.min(80);
    }
    if old_guard && damage == 0 {
        // Let wounded helpers stay behind cover instead of leaving the fight.
        return exposure(&a.enemy, m.hp, q, prev) as i32 * 3 / 4;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enemy(position: P2, facing: &str) -> MouseDto {
        MouseDto {
            position,
            facing: facing.into(),
            hp: 100,
            ..Default::default()
        }
    }

    fn value(m: &MouseDto, enemies: Vec<MouseDto>, wall: Option<P2>) -> i32 {
        let mut cells: HashSet<_> = (-10..=10)
            .flat_map(|x| (-6..=6).map(move |y| [x, y]))
            .collect();
        if let Some(q) = wall {
            cells.remove(&q);
        }
        let busy = enemies
            .iter()
            .map(|e| e.position)
            .chain([m.position])
            .collect();
        let a = Arena {
            enemy: enemies,
            ..Default::default()
        };
        bonus(&a, m, [0, 0], [-1, 0], &cells, &busy, false, false)
    }

    #[test]
    fn crossfire_requires_distinct_open_landings() {
        let m = MouseDto {
            hp: 70,
            position: [-1, 0],
            dash_cooldown: 2,
            ..Default::default()
        };
        let rear = enemy([-4, 0], "right");
        let side = enemy([0, 4], "up");
        assert_eq!(value(&m, vec![rear.clone()], None), 0);
        assert_eq!(
            value(&m, vec![rear.clone(), enemy([-3, 1], "right")], None),
            0
        );
        assert_eq!(value(&m, vec![rear.clone(), side.clone()], Some([0, 1])), 0);
        assert!(value(&m, vec![rear, side], None) < 0);
    }

    #[test]
    fn cover_and_personal_protection() {
        let mut m = MouseDto {
            hp: 40,
            position: [-1, 0],
            dash_cooldown: 1,
            ..Default::default()
        };
        let mut rear = enemy([-4, 0], "right");
        assert!(value(&m, vec![rear.clone()], None) < 0);
        assert!(value(&m, vec![rear.clone()], Some([-2, 0])) > 0);
        m.immunity_turns = 2;
        assert_eq!(value(&m, vec![rear.clone()], None), 0);
        m.immunity_turns = 1;
        assert!(value(&m, vec![rear.clone()], None) < 0);
        rear.dash_cooldown = 2;
        assert_eq!(value(&m, vec![rear], None), 0);
    }
}
