//! Independent PvP experiments on top of frozen 2.2.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_v2::CustomsV2,
    model::Dir,
};
use std::collections::HashSet;

#[derive(Default, Clone, Copy)]
pub(crate) struct Options {
    pub finish: bool,
    pub cover: bool,
    pub pivot: bool,
    pub flank: bool,
}
impl CustomsV2 {
    pub fn customs24() -> Self {
        Self::with_options24(Options {
            finish: true,
            cover: true,
            pivot: true,
            flank: true,
        })
    }

    pub(crate) fn trial24(name: &str) -> Option<Self> {
        let mut opts = Options::default();
        match name {
            "finish24" => opts.finish = true,
            "cover24" => opts.cover = true,
            "pivot24" => opts.pivot = true,
            "flank24" => opts.flank = true,
            "joint24" => return Some(Self::customs24()),
            _ => return None,
        }
        Some(Self::with_options24(opts))
    }
}

/// A turn in place changes facing before simultaneous hits. Only give up a
/// move when a single visible attack could be lethal and facing it can help.
pub(crate) fn pivot(
    a: &Arena,
    m: &MouseDto,
    cells: &HashSet<P2>,
    busy: &HashSet<P2>,
) -> Option<Dir> {
    if m.dash_cooldown == 0
        || !(21..=50).contains(&m.hp)
        || m.immunity_turns > 0
        || m.equipment.armor > 0
    {
        return None;
    }
    let current = Dir::parse(&m.facing)?;
    let mut danger = None;
    for e in &a.enemy {
        if e.dash_cooldown != 0 {
            continue;
        }
        let dir = Dir::parse(&e.facing)?;
        let (dx, dy) = dir.delta();
        let x = m.position[0] - e.position[0];
        let y = m.position[1] - e.position[1];
        let end = [m.position[0] - dx, m.position[1] - dy];
        let range = if e.pocket.cheese > 0 { 11 } else { 8 } + 2 * i32::from(e.equipment.boots > 0);
        if dx * x + dy * y < 0
            || (x - dx).abs() + (y - dy).abs() > range
            || (end != e.position && (!cells.contains(&end) || busy.contains(&end)))
        {
            continue;
        }
        if danger.is_some() {
            return None;
        }
        danger = Some(dir);
    }
    let dir = danger?;
    let damage = if dir == current {
        50
    } else if dir.opposite() == current {
        20
    } else {
        30
    };
    (damage >= m.hp).then(|| dir.opposite())
}

/// Score a rear approach, including full HP targets that the original
/// pursuit ignores. The last step must leave a free line along the corridor.
pub(crate) fn flank(enemies: &[MouseDto], q: P2, prev: P2, cells: &HashSet<P2>, busy: &HashSet<P2>) -> u32 {
    let step = (q[0] - prev[0], q[1] - prev[1]);
    enemies
        .iter()
        .filter_map(|e| {
            if e.immunity_turns > 1
                || e.equipment.armor > 0
                || Dir::parse(&e.facing)?.delta() != step
            {
                return None;
            }
            let x = e.position[0] - q[0];
            let y = e.position[1] - q[1];
            let d = x * step.0 + y * step.1;
            if !(1..=9).contains(&d) || x.abs() + y.abs() != d {
                return None;
            }
            if (1..d).any(|i| {
                let at = [q[0] + i * step.0, q[1] + i * step.1];
                !cells.contains(&at) || busy.contains(&at)
            }) {
                return None;
            }
            Some(540 + u32::from(e.hp <= 50) * 730 + u32::from(e.dash_cooldown > 1) * 180)
        })
        .max()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(x: i32, hp: i32, cd: u32) -> MouseDto {
        MouseDto {
            id: x.to_string(),
            position: [x, 18],
            facing: "right".into(),
            hp,
            dash_cooldown: cd,
            speed: 5,
            ..Default::default()
        }
    }

    #[test]
    fn pivot_only_if_one_threat_can_be_survived() {
        let mut a = Arena {
            enemy: vec![mouse(402, 100, 0)],
            ..Default::default()
        };
        let cells = (400..=419).map(|x| [x, 18]).collect();
        let face = |a: &Arena, m: &MouseDto| pivot(a, m, &cells, &HashSet::new());
        assert_eq!(face(&a, &mouse(406, 50, 2)), Some(Dir::Left));
        for m in [
            mouse(406, 20, 2),
            mouse(406, 60, 2),
            mouse(406, 40, 0),
            mouse(415, 40, 2),
        ] {
            assert!(face(&a, &m).is_none());
        }
        a.enemy.push(mouse(401, 100, 0));
        assert!(face(&a, &mouse(406, 50, 2)).is_none());
    }

    #[test]
    fn rear_line_is_directional_and_requires_clear_floor() {
        let a = Arena {
            enemy: vec![mouse(407, 100, 0)],
            ..Default::default()
        };
        let cells = (400..=419).map(|x| [x, 18]).collect();
        let value = |x, busy: &HashSet<P2>| flank(&a.enemy, [402, 18], [x, 18], &cells, busy);
        assert!(value(401, &HashSet::new()) > 0);
        assert_eq!(value(403, &HashSet::new()), 0);
        assert_eq!(value(401, &HashSet::from([[405, 18]])), 0);
    }
}
