//! Give a slow PvP start one last affordable delivery attempt.
//! Wait for enough evidence, then require time for the actual spawn's detour.
use crate::{
    api::{Arena, P2},
    cartographer::Cartographer,
    customs_v2::CustomsV2,
    engine::TeamCmd,
};

pub struct Switch24 {
    round: Option<(String, P2)>,
    previous: Option<u32>,
    squad: Vec<String>,
    active: u32,
    completed: u32,
    launched: bool,
    journey: Option<Cartographer>,
    customs: CustomsV2,
}

impl Default for Switch24 {
    fn default() -> Self {
        Self {
            round: None,
            previous: None,
            squad: vec![],
            active: 0,
            completed: 0,
            launched: false,
            journey: None,
            customs: CustomsV2::customs24(),
        }
    }
}

impl Switch24 {
    pub fn attempts(&self) -> u32 {
        u32::from(self.launched)
    }

    fn send(&self, a: &Arena, size: P2, remaining: u32) -> bool {
        if self.launched
            || self.active < 440
            || self.completed * 100 >= self.active * 55
            || remaining > 340
        {
            return false;
        }
        let [x, y] = size.map(|n| n / 2);
        // Budget twice the direct path plus 32 turns for exploration and loot.
        // Require at least five viable carriers, not just one fast outlier.
        a.mice
            .iter()
            .filter(|m| {
                let direct = m.position[0].abs_diff(x) + m.position[1].abs_diff(y);
                direct * 2 <= m.speed.saturating_mul(remaining.saturating_sub(32)) && m.speed > 0
            })
            .count()
            >= 5
    }

    pub fn decide(&mut self, a: &Arena, size: P2, remaining: u32) -> TeamCmd {
        if remaining == 0
            || size.iter().any(|v| !(3..=2048).contains(v))
            || a.mice
                .iter()
                .any(|m| (0..2).any(|i| !(0..size[i]).contains(&m.position[i])))
        {
            return TeamCmd::default();
        }
        if self
            .round
            .as_ref()
            .is_none_or(|(id, board)| *id != a.round_id || *board != size)
        {
            *self = Self {
                round: Some((a.round_id.clone(), size)),
                ..Self::default()
            };
        }
        // Completed dashes are a pace proxy only. Ignore gaps and duplicate frames.
        if !self.launched
            && !self.squad.is_empty()
            && self.previous.and_then(|t| t.checked_add(1)) == Some(a.turn_no)
        {
            self.active += 1;
            self.completed += a
                .moves
                .iter()
                .filter(|r| r.action == "dash" && r.completed && self.squad.contains(&r.mouse_id))
                .count() as u32;
        }
        self.previous = Some(a.turn_no);
        let fresh = !a.mice.is_empty() && a.mice.iter().all(|m| !self.squad.contains(&m.id));
        if fresh || a.mice.is_empty() {
            self.journey = None;
            if fresh && self.send(a, size, remaining) {
                self.launched = true;
                self.journey = Some(Cartographer::default());
            }
        }
        self.squad.clear();
        self.squad.extend(a.mice.iter().map(|m| m.id.clone()));
        if let Some(courier) = &mut self.journey {
            courier.decide(a, size, remaining)
        } else {
            self.customs.decide(a, Some(size))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult};

    const SIZE: P2 = [823; 2];
    fn squad(id: &str, turn: u32) -> Arena {
        Arena {
            round_id: "r1".into(),
            turn_no: turn,
            mice: (0..7)
                .map(|k| MouseDto {
                    id: format!("{id}{k}"),
                    position: [408 + k, 12],
                    hp: 100,
                    speed: 5,
                    facing: "down".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_slow_start_with_route_slack_qualifies() {
        let mut policy = Switch24 {
            active: 440,
            completed: 241,
            ..Default::default()
        };
        let mut a = squad("a", 681);
        assert!(policy.send(&a, SIZE, 220));
        assert!(!policy.send(&a, SIZE, 341));
        assert!(!policy.send(&a, SIZE, 180));
        policy.completed = 242;
        assert!(!policy.send(&a, SIZE, 220));
        policy.completed = 0;
        policy.active = 439;
        assert!(!policy.send(&a, SIZE, 220));
        policy.active = 440;
        for (i, m) in a.mice.iter_mut().enumerate() {
            m.position = [127 + i as i32, 127];
        }
        assert!(!policy.send(&a, SIZE, 220));
        assert!(policy.send(&a, SIZE, 270));
        a.mice.truncate(4);
        assert!(!policy.send(&a, SIZE, 270));
    }

    #[test]
    fn one_full_journey_and_then_pvp_until_reset() {
        let mut bot = Switch24::default();
        bot.decide(&squad("a", 600), SIZE, 301);
        bot.active = 440;
        bot.decide(&squad("a", 601), SIZE, 300);
        assert_eq!(bot.attempts(), 0);
        bot.decide(&squad("b", 602), SIZE, 299);
        assert_eq!(bot.attempts(), 1);
        assert!(bot.journey.is_some());
        let mut survivors = squad("b", 603);
        survivors.mice.truncate(2);
        survivors.mice[0].pocket.coins = 7;
        bot.decide(&survivors, SIZE, 298);
        assert!(bot.journey.is_some());
        bot.decide(&squad("c", 604), SIZE, 297);
        assert!(bot.journey.is_none());
        assert_eq!(bot.attempts(), 1);
        let mut next = squad("d", 1);
        next.round_id = "r2".into();
        bot.decide(&next, SIZE, 900);
        assert_eq!((bot.attempts(), bot.active), (0, 0));
    }

    #[test]
    fn skip_gaps_duplicates_and_unrelated_actions() {
        let mut bot = Switch24::default();
        bot.decide(&squad("a", 1), SIZE, 900);
        let mut a = squad("a", 2);
        for (id, action, completed) in [
            ("a0", "dash", true),
            ("a1", "move", true),
            ("a2", "dash", false),
            ("x", "dash", true),
        ] {
            a.moves.push(MoveResult {
                mouse_id: id.into(),
                action: action.into(),
                completed,
                ..Default::default()
            });
        }
        bot.decide(&a, SIZE, 899);
        bot.decide(&a, SIZE, 899);
        a.turn_no = 4;
        bot.decide(&a, SIZE, 897);
        assert_eq!((bot.active, bot.completed), (1, 1));
    }
}
