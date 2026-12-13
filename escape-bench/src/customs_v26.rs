//! Experiments on top of 2.5. Input is restricted to the current team view.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_v2::CustomsV2,
    engine::TeamCmd,
};

#[derive(Default, Clone, Copy)]
pub(crate) struct Options {
    pub support: bool,
    pub evade: bool,
    pub angles: bool,
    pub pressure: bool,
    pub forecast: bool,
    pub pivot: bool,
    pub sweep: bool,
    pub neutral: bool,
    pub reverse: bool,
}

impl CustomsV2 {
    /// Frozen before the paired tests on maps 26301–26310 and 26401–26410.
    pub fn customs26() -> Self {
        Self::from_mask26(127)
    }

    pub(crate) fn trial26(name: &str) -> Option<Self> {
        let bits = name.strip_prefix("m26-")?.parse::<u16>().ok()?;
        if !(1..=511).contains(&bits) || (bits & (128 | 256) != 0 && bits & 4 == 0) {
            return None;
        }
        Some(Self::from_mask26(bits))
    }

    fn from_mask26(bits: u16) -> Self {
        Self::customs25().mutate24(|w| {
            w.opts26 = Options {
                support: bits & 1 != 0,
                evade: bits & 2 != 0,
                angles: bits & 4 != 0,
                pressure: bits & 8 != 0,
                forecast: bits & 16 != 0,
                pivot: bits & 32 != 0,
                sweep: bits & 64 != 0,
                neutral: bits & 128 != 0,
                reverse: bits & 256 != 0,
            };
        })
    }
}

/// Anchors are the planned stops of allies, or their observed positions
/// when they have no command yet. Never assume a just-used dash is ready.
pub(crate) fn anchors(a: &Arena, m: &MouseDto, cmd: &TeamCmd) -> Vec<(P2, bool)> {
    a.mice
        .iter()
        .filter(|o| o.id != m.id)
        .map(|o| {
            let order = cmd.mice.iter().find(|c| c.id == o.id);
            let dash = order.is_some_and(|c| c.target.is_some());
            let stop = order
                .and_then(|c| c.path.as_ref())
                .and_then(|path| path.iter().rev().nth(usize::from(dash)))
                .copied();
            (stop.unwrap_or(o.position), !dash && o.dash_cooldown <= 1)
        })
        .collect()
}

pub(crate) fn support(q: P2, allies: &[(P2, bool)], m: &MouseDto) -> u32 {
    allies
        .iter()
        .map(|(pos, ready)| {
            let d = q[0].abs_diff(pos[0]) + q[1].abs_diff(pos[1]);
            let value = match d {
                0..=1 => 20,
                2..=6 => 105,
                7..=13 => 15 * (14 - d),
                _ => 0,
            };
            value * if *ready && m.dash_cooldown > 1 { 2 } else { 1 }
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MouseCmd;
    use std::collections::HashSet;

    fn mouse(id: &str, position: P2) -> MouseDto {
        MouseDto {
            id: id.into(),
            position,
            facing: "right".into(),
            hp: 100,
            speed: 8,
            ..Default::default()
        }
    }

    #[test]
    fn dash_support_uses_landing_and_spends_readiness() {
        let mut m = mouse("a", [411, 18]);
        m.dash_cooldown = 2;
        let a = Arena {
            mice: vec![m.clone(), mouse("b", [416, 18])],
            ..Default::default()
        };
        let mut c = TeamCmd::default();
        assert_eq!(support(m.position, &anchors(&a, &m, &c), &m), 210);
        c.mice.push(MouseCmd {
            id: "b".into(),
            target: Some("enemy".into()),
            path: Some(vec![[417, 18], [418, 18]]),
            ..Default::default()
        });
        let allies = anchors(&a, &m, &c);
        assert_eq!(allies, vec![([417, 18], false)]);
        assert_eq!(support(m.position, &allies, &m), 105);
        assert_eq!(support([431, 18], &allies, &m), 0);
    }

    #[test]
    fn chip_guard_only_when_exposed_and_still_cooling() {
        let mut m = mouse("a", [411, 18]);
        m.dash_cooldown = 2;
        let a = Arena {
            enemy: vec![mouse("e", [408, 18])],
            ..Default::default()
        };
        let cells = (408..=412).map(|x| [x, 18]).collect();
        let score = |m: &MouseDto, enabled| {
            crate::customs_survival24::bonus(
                &a,
                m,
                [412, 18],
                m.position,
                &cells,
                &HashSet::new(),
                enabled,
                false,
            )
        };
        assert_eq!(score(&m, false), 0);
        assert_eq!(score(&m, true), -300);
        m.immunity_turns = 2;
        assert_eq!(score(&m, true), 0);
        m.immunity_turns = 0;
        m.dash_cooldown = 1;
        assert_eq!(score(&m, true), 0);
    }

    #[test]
    fn angles_choose_alternative_simple_paths_and_reset() {
        let mut a = Arena {
            mice: vec![
                mouse("a", [411, 18]),
                mouse("b", [394, 18]),
                mouse("c", [429, 18]),
            ],
            cells: (400..=422)
                .flat_map(|x| (9..=27).map(move |y| [x, y]))
                .collect(),
            round_id: "A".into(),
            ..Default::default()
        };
        a.mice[0].dash_cooldown = 1;
        let mut changed = false;
        let mut trial = CustomsV2::trial26("m26-4").unwrap();
        for x in 412..=421 {
            for y in 10..=26 {
                a.round_id = format!("{x}_{y}");
                a.enemy = vec![mouse("e", [x, y])];
                let path = |p: &mut CustomsV2| {
                    p.decide(&a, Some([823; 2]))
                        .mice
                        .into_iter()
                        .find(|c| c.id == "a")
                        .unwrap()
                        .path
                        .unwrap()
                };
                let route = path(&mut trial);
                assert_eq!(route, path(&mut CustomsV2::trial26("m26-4").unwrap()));
                changed |= route != path(&mut CustomsV2::customs25());
                assert!(route.len() <= 8);
                let mut prev = a.mice[0].position;
                let mut visited = HashSet::from([prev]);
                for q in route {
                    assert!(visited.insert(q) && a.cells.contains(&q));
                    assert_eq!(prev[0].abs_diff(q[0]) + prev[1].abs_diff(q[1]), 1);
                    prev = q;
                }
            }
        }
        assert!(changed);
    }

    #[test]
    fn reverse_requires_a_free_extra_step() {
        let mut a = Arena {
            mice: vec![
                mouse("a", [411, 18]),
                mouse("b", [394, 18]),
                mouse("c", [429, 18]),
            ],
            enemy: vec![mouse("e", [411, 17])],
            cells: vec![[411, 17], [412, 17], [411, 18], [412, 18], [413, 18]],
            ..Default::default()
        };
        a.enemy[0].facing = "left".into();
        a.mice[0].dash_cooldown = 1;
        a.mice[0].speed = 3;
        // A rear approach from the lower row requires the extra step.
        let path = |scene: &Arena, mask| {
            CustomsV2::trial26(&format!("m26-{mask}"))
                .unwrap()
                .decide(scene, Some([823; 2]))
                .mice
                .into_iter()
                .find(|cmd| cmd.id == "a")
                .unwrap()
                .path
                .unwrap()
        };
        let back = vec![[412, 18], [413, 18], [412, 18]];
        assert_eq!(path(&a, 260), back);
        assert_eq!(path(&a, 388), back);
        assert_ne!(path(&a, 4), back);
        a.traps.push(crate::api::BallDto {
            position: [413, 18],
            active: true,
            ..Default::default()
        });
        assert_ne!(path(&a, 260), back);
        a.traps.clear();
        a.mice.push(mouse("d", [413, 18]));
        assert_ne!(path(&a, 260), back);
    }

    #[test]
    fn trials_preserve_recall_and_target_visibility() {
        for n in (1..=127).chain([132, 260, 388]) {
            let mut bot = CustomsV2::trial26(&format!("m26-{n}")).unwrap();
            let mut a = Arena {
                mice: vec![
                    mouse("a", [411, 18]),
                    mouse("b", [412, 17]),
                    mouse("c", [412, 19]),
                ],
                enemy: vec![mouse("e", [413, 18])],
                cells: (410..=414)
                    .flat_map(|x| (16..=20).map(move |y| [x, y]))
                    .collect(),
                ..Default::default()
            };
            let first = bot.decide(&a, Some([823; 2]));
            assert!(!first.recall && first.mice.iter().all(|c| c.target.is_none()));
            a.mice.pop();
            a.turn_no += 1;
            assert!(bot.decide(&a, Some([823; 2])).recall);
            a.enemy[0].seen_by = Some(vec!["a".into()]);
            a.turn_no += 1;
            let c = bot.decide(&a, Some([823; 2]));
            assert!(!c.recall);
            assert!(c
                .mice
                .iter()
                .any(|o| o.id == "a" && o.target.as_deref() == Some("e")));
        }
    }
}
