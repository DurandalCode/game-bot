//! Independent, opt-in changes on the frozen 2.6 search.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_v2::CustomsV2,
};

#[derive(Default, Clone, Copy)]
pub(crate) struct Options {
    pub multiple: bool,
    pub open: bool,
    pub finish_round: bool,
    pub advance: bool,
    pub rally: bool,
    pub delay: bool,
    pub guard: bool,
    pub stationary: bool,
    pub turn_back: bool,
    pub scout: bool,
    pub fragile: bool,
}

impl CustomsV2 {
    pub(crate) fn trial27(name: &str) -> Option<Self> {
        let bits = name.strip_prefix("m27-")?.parse::<u16>().ok()?;
        if !(1..=511).contains(&bits) || bits & (256 | 16) == (256 | 16) {
            return None;
        }
        Some(Self::from_mask27(bits))
    }

    /// Frozen before running 27301..=27310 and 27401..=27410.
    pub fn customs27() -> Self {
        Self::from_mask27(180)
    }

    fn from_mask27(bits: u16) -> Self {
        Self::customs26().mutate24(|w| {
            w.opts27 = Options {
                multiple: bits & 1 != 0,
                open: bits & 2 != 0,
                finish_round: bits & 4 != 0,
                advance: bits & 8 != 0,
                rally: bits & 16 != 0,
                delay: bits & 32 != 0,
                guard: bits & 64 != 0,
                stationary: bits & 128 != 0,
                turn_back: bits & 256 != 0,
                ..Options::default()
            };
        })
    }
}

fn dist(p: P2, q: P2) -> u32 {
    p[0].abs_diff(q[0]) + p[1].abs_diff(q[1])
}

// A visible contact just outside next-turn range can be a better direction
// than a tangent along the ring. Never replace a pursuit or a closer target.
pub(crate) fn rally(a: &Arena, m: &MouseDto) -> Option<P2> {
    let nearest = a
        .enemy
        .iter()
        .filter(|e| e.immunity_turns <= 1)
        .map(|e| (dist(m.position, e.position), e.position))
        .min()?;
    let reach = m.speed + 9;
    (nearest.0 > reach && nearest.0 <= reach + 14).then_some(nearest.1)
}

pub(crate) fn progress(start: P2, q: P2, goal: P2) -> i32 {
    (dist(start, goal) as i32 - dist(q, goal) as i32) * 55
}

pub(crate) fn can_wait(a: &Arena) -> bool {
    a.mice.iter().any(|m| {
        m.dash_cooldown <= 1
            && m.hp >= 30
            && a.enemy.iter().any(|e| {
                (1..=50).contains(&e.hp)
                    && e.immunity_turns <= 1
                    && e.equipment.armor == 0
                    && dist(m.position, e.position) <= 10
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{customs_sweep26::sweep, customs_v2::Variant, customs_v25::contact};
    use std::collections::HashSet;

    fn mouse(x: i32, y: i32) -> MouseDto {
        MouseDto {
            id: format!("{x}_{y}"),
            position: [x, y],
            facing: "right".into(),
            hp: 100,
            speed: 8,
            ..Default::default()
        }
    }

    #[test]
    fn ranked_policy_tracks_frozen_candidate_on_public_frames() {
        let mut named = crate::lineup::Bot::by_name("customs27").unwrap();
        let mut trial = CustomsV2::trial27("m27-180").unwrap();
        let mut a = Arena {
            mice: vec![mouse(411, 18)],
            enemy: vec![mouse(415, 18)],
            cells: (400..=440).flat_map(|x| (14..=22).map(move |y| [x, y])).collect(),
            ..Default::default()
        };
        a.enemy[0].hp = 50;
        for id in ["A", "B"] {
            a.round_id = id.into();
            for left in (1..=9).rev() {
                a.turn_no = 900 - left;
                let x = named.decide(&a, left, 823);
                let y = trial.decide_timed(&a, Some([823; 2]), left);
                assert_eq!(x.recall, y.recall);
                assert_eq!(x.mice, y.mice);
                assert_eq!(x.recall, left == 8);
                assert!(x.mice.iter().all(|o| o.target.is_none()));
            }
        }
        for bad in ["m27-0", "m27-272", "m27-512", "m27-x"] {
            assert!(crate::lineup::Bot::by_name(bad).is_none());
        }
    }

    #[test]
    fn wait_is_limited_and_resets_on_new_round() {
        let mut a = Arena {
            mice: vec![mouse(411, 18)],
            enemy: vec![mouse(415, 18)],
            cells: (405..=421).map(|x| [x, 18]).collect(),
            round_id: "A".into(),
            ..Default::default()
        };
        a.enemy[0].hp = 50;
        let mut bot = CustomsV2::trial27("m27-32").unwrap();
        let mut first = CustomsV2::trial27("m27-4").unwrap();
        let run =
            |p: &mut CustomsV2, a: &Arena, n| p.run_timed(a, Some([823; 2]), Variant::Customs21, n);
        assert!(run(&mut first, &a, 7).recall);
        assert!(!run(&mut first, &a, 6).recall);
        assert!(!run(&mut bot, &a, 9).recall);
        a.turn_no += 1;
        assert!(run(&mut bot, &a, 8).recall);
        a.round_id = "B".into();
        assert!(!run(&mut bot, &a, 9).recall);
        a.mice.extend([mouse(408, 18), mouse(410, 18)]);
        a.turn_no += 1;
        assert!(!run(&mut first, &a, 12).recall);
    }

    #[test]
    fn multiple_values_only_real_unblocked_second_and_third_lines() {
        let m = mouse(411, 18);
        let floor = (411..=421)
            .flat_map(|x| (14..=22).map(move |y| [x, y]))
            .collect();
        let enemies = [
            mouse(418, 18),
            mouse(418, 16),
            mouse(418, 20),
            mouse(418, 21),
        ];
        let score = |n, busy: &HashSet<P2>, flag| {
            contact(&enemies[..n], &m, [412, 18], [411, 18], &floor, busy, flag)
        };
        let empty = HashSet::new();
        let base = score(1, &empty, false);
        assert_eq!(score(1, &empty, true), base);
        assert_eq!(score(2, &empty, true), base + 115);
        assert_eq!(score(2, &HashSet::from([[417, 16]]), true), base);
        assert_eq!(score(3, &empty, true), base + 170);
        assert_eq!(score(4, &empty, true), base + 170);
    }

    #[test]
    fn no_reversal_when_ahead_or_already_close() {
        let m = mouse(411, 18);
        let mut a = Arena {
            enemy: vec![mouse(390, 18)],
            ..Default::default()
        };
        let gain = |a: &Arena| {
            sweep(a, &m, [411; 2], 393)
                .unwrap()
                .towards_contacts(a, &m)
                .bonus([403, 18])
        };
        assert_eq!(gain(&a), 360);
        assert_eq!(rally(&a, &m), Some([390, 18]));
        assert!(progress(m.position, [403, 18], [390, 18]) > 0);
        a.enemy.push(mouse(431, 18));
        assert_eq!(gain(&a), 0);
        a.enemy.push(mouse(420, 18));
        assert_eq!(rally(&a, &m), None);
        assert!(sweep(&a, &m, [411; 2], 393).is_none());
        assert!(CustomsV2::trial27("m27-272").is_none());
    }
}
