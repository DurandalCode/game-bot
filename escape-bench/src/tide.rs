//! Allocate complete expeditions. Never turn a loaded party away from the exit.
use crate::{
    api::{Arena, P2},
    cartographer::Cartographer,
    courier2::{BallRule, Dispatch, Escort, GuideStats, Trail},
    customs_v2::CustomsV2,
    engine::TeamCmd,
};

#[derive(Clone, Copy)]
pub enum Timing {
    Bank,
    Finale,
    Early,
    Route,
    Open,
    Route310,
    Open310,
    Medic,
    Shelter,
    Trace,
    Window,
    Guide,
    Screen,
    Guard,
    Near,
    Ball(BallRule),
    Speed(Dispatch),
    Drive26,
    Flex,
    Reflect,
    Pilot,
    Porter,
    Spacing,
    Relief,
    Chart,
    Beacon,
    Swing,
    Rescue,
    Late,
    Relay,
    Salvage,
    Gate,
    Supply,
    Cash,
    UntilPaid,
    Weak,
}

pub struct Tide {
    timing: Timing,
    round: Option<(String, P2)>,
    previous: Option<u32>,
    squad: Vec<String>,
    active: u32,
    completed: u32,
    exploring: bool,
    delivered: bool,
    loaded: Vec<String>,
    attempts: u32,
    idle: u8,
    release_until: u32,
    consecutive: u8,
    customs: CustomsV2,
    courier: Cartographer,
}

impl Tide {
    pub fn new(timing: Timing) -> Self {
        Self {
            timing,
            round: None,
            previous: None,
            squad: vec![],
            active: 0,
            completed: 0,
            exploring: false,
            delivered: false,
            loaded: vec![],
            attempts: 0,
            idle: 0,
            release_until: 0,
            consecutive: 0,
            customs: if matches!(
                timing,
                Timing::Drive26
                    | Timing::Flex
                    | Timing::Reflect
                    | Timing::Pilot
                    | Timing::Porter
                    | Timing::Spacing
                    | Timing::Relief
                    | Timing::Chart
                    | Timing::Beacon
                    | Timing::Swing
                    | Timing::Rescue
            ) {
                CustomsV2::customs26()
            } else if matches!(timing, Timing::Speed(_)) {
                CustomsV2::customs25()
            } else {
                CustomsV2::customs24()
            },
            courier: match timing {
                Timing::Open | Timing::Open310 => Cartographer::open24(),
                Timing::Medic => Cartographer::routed(Trail::Medic),
                Timing::Shelter => Cartographer::routed(Trail::Shelter),
                Timing::Relay => Cartographer::routed(Trail::Relay),
                Timing::Salvage => Cartographer::routed(Trail::Salvage),
                Timing::Window => Cartographer::escorted(Escort::Window),
                Timing::Guide => Cartographer::escorted(Escort::Guide),
                Timing::Late => Cartographer::ball_rule(BallRule::Freight),
                Timing::Speed(policy) => Cartographer::dispatch(policy),
                Timing::Chart | Timing::Swing => Cartographer::fallback(Dispatch::Topup),
                Timing::Rescue => Cartographer::fallback(Dispatch::Rescue),
                Timing::Beacon => Cartographer::fallback(Dispatch::Beacon),
                Timing::Flex => Cartographer::dispatch(Dispatch::Topup),
                Timing::Reflect => Cartographer::reflect(),
                Timing::Pilot => Cartographer::pilot(),
                Timing::Porter | Timing::Relief => Cartographer::porter(),
                Timing::Spacing => Cartographer::spacing(),
                Timing::Drive26 => Cartographer::dispatch(Dispatch::Drive),
                Timing::Ball(rule) => Cartographer::ball_rule(rule),
                Timing::Near => Cartographer::escorted(Escort::Near),
                Timing::Guard => Cartographer::escorted(Escort::Guard),
                Timing::Screen => Cartographer::escorted(Escort::Screen),
                Timing::Trace => Cartographer::routed(Trail::Trace),
                Timing::Gate | Timing::Route | Timing::Route310 => Cartographer::route24(),
                Timing::Supply => Cartographer::trail(Trail::Supply24),
                Timing::Bank => Cartographer::trail(Trail::Raid),
                Timing::UntilPaid | Timing::Weak => Cartographer::trail(Trail::Forage),
                Timing::Finale | Timing::Early | Timing::Cash => Cartographer::default(),
            },
        }
    }

    pub fn guide_stats(&self) -> Option<&GuideStats> {
        self.courier.guide_stats()
    }

    pub fn exploring(&self) -> bool {
        self.exploring
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    fn send(&self, left: u32) -> bool {
        match self.timing {
            // One more opportunity to score when there is no evidence of
            // any payout yet. Never cut a journey short to switch modes.
            Timing::Speed(Dispatch::Express) if !self.delivered => left >= 145,
            // Bank early PvP. Open multiple courier trips, preferentially
            // from short rooms, without recalling a party for the transition.
            Timing::Swing => (145..=570).contains(&left),
            Timing::Relief if !self.delivered && self.attempts >= 3 => left >= 265,
            Timing::Flex
            | Timing::Reflect
            | Timing::Pilot
            | Timing::Porter
            | Timing::Spacing
            | Timing::Relief => left >= 120,
            Timing::Drive26 | Timing::Chart | Timing::Beacon | Timing::Rescue => left >= 145,
            Timing::Speed(policy) if policy.long_run() => left >= 145,
            Timing::Finale
            | Timing::Open
            | Timing::Route
            | Timing::Supply
            | Timing::Medic
            | Timing::Shelter
            | Timing::Relay
            | Timing::Salvage
            | Timing::Window
            | Timing::Guide
            | Timing::Screen
            | Timing::Guard
            | Timing::Near
            | Timing::Speed(_)
            | Timing::Ball(_)
            | Timing::Trace => left >= 210,
            Timing::Early | Timing::Open310 | Timing::Route310 => left >= 310,
            // A separate hybrid control. Invest one fresh squad late in the
            // round and preserve the PvP opening. Never send a partial squad.
            Timing::Late => self.attempts == 0 && (235..=355).contains(&left),
            Timing::Cash => !self.delivered && left >= 210,
            _ if self.delivered || left < 240 => false,
            Timing::Bank => self.attempts < 2 && left >= 470,
            Timing::UntilPaid => left >= 310,
            Timing::Gate => {
                self.attempts == 0
                    && left >= 430
                    && self.active >= 130
                    && self.completed * 100 < self.active * 55
            }
            Timing::Weak => {
                self.attempts == 0 && self.active >= 190 && self.completed * 100 < self.active * 49
            }
        }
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
            .is_none_or(|(id, board)| id != &a.round_id || *board != size)
        {
            *self = Self::new(self.timing);
            self.round = Some((a.round_id.clone(), size));
        }
        if self.previous.and_then(|t| t.checked_add(1)) == Some(a.turn_no) && !self.squad.is_empty()
        {
            if self.exploring {
                // A missing mouse alone is not evidence of a delivery.
                self.delivered |= a.moves.iter().any(|r| {
                    r.action == "move"
                        && !r.alive
                        && r.completed
                        && r.position == size.map(|v| v / 2)
                        && self.loaded.contains(&r.mouse_id)
                });
            } else {
                self.active += 1;
                self.completed += a
                    .moves
                    .iter()
                    .filter(|r| {
                        r.action == "dash" && r.completed && self.squad.contains(&r.mouse_id)
                    })
                    .count() as u32;
            }
        }
        // The ball tracker drops its phase after a missing observation.
        // Never relax its older lane warnings until fresh evidence accumulates.
        if self.previous.and_then(|t| t.checked_add(1)) != Some(a.turn_no) {
            self.idle = 0;
            self.release_until = 0;
            self.consecutive = 0;
        }
        let resumed = self.previous.is_none()
            && a.turn_no > 1
            && matches!(
                self.timing,
                Timing::Flex | Timing::Pilot | Timing::Porter | Timing::Spacing | Timing::Relief
            )
            && a.mice.iter().any(|m| m.pocket.coins != 0)
            && a.mice.len() < 5
            && remaining >= 145;
        self.previous = Some(a.turn_no);
        let fresh = !a.mice.is_empty() && a.mice.iter().all(|m| !self.squad.contains(&m.id));
        if fresh {
            // The ring is circular but movement is orthogonal. Prefer spawns
            // near one of the axes for a single early rescue expedition.
            let gate = !matches!(self.timing, Timing::Gate)
                || a.mice
                    .iter()
                    .filter(|m| {
                        let distance = m.position[0].abs_diff(size[0] / 2)
                            + m.position[1].abs_diff(size[1] / 2);
                        distance <= m.speed.saturating_mul(96)
                    })
                    .count()
                    >= 5;
            // Allow two walking steps per unit of Manhattan progress, plus
            // 20 turns for exploration and congestion. Commit only at spawn.
            let timely = !matches!(
                self.timing,
                Timing::Flex
                    | Timing::Reflect
                    | Timing::Pilot
                    | Timing::Porter
                    | Timing::Spacing
                    | Timing::Relief
            ) || a
                .mice
                .iter()
                .filter(|m| {
                    let distance =
                        m.position[0].abs_diff(size[0] / 2) + m.position[1].abs_diff(size[1] / 2);
                    (2 * distance).div_ceil(m.speed.max(1)) + 20 <= remaining
                })
                .count()
                >= 5;
            let window = !matches!(self.timing, Timing::Swing)
                || self.attempts > 0
                || remaining <= 450
                || a.mice
                    .iter()
                    .filter(|m| {
                        let distance = m.position[0].abs_diff(size[0] / 2)
                            + m.position[1].abs_diff(size[1] / 2);
                        distance <= m.speed.saturating_mul(61)
                    })
                    .count()
                    >= 5;
            self.idle = 0;
            self.release_until = 0;
            self.consecutive = 0;
            self.exploring =
                resumed || (a.mice.len() >= 5 && self.send(remaining) && gate && timely && window);
            self.attempts += u32::from(self.exploring);
        }
        self.squad.clear();
        self.loaded.clear();
        for m in &a.mice {
            self.squad.push(m.id.clone());
            if m.pocket.coins != 0 {
                self.loaded.push(m.id.clone());
            }
        }
        if self.exploring {
            self.courier.set_paid(self.delivered);
            let flex = matches!(
                self.timing,
                Timing::Flex | Timing::Pilot | Timing::Porter | Timing::Spacing | Timing::Relief
            );
            if flex {
                // A short ball corridor can be permanently closed by five
                // historical lanes. Only release the history, never today's
                // forecast. Ferry also checks hidden tracks for healthy mice.
                self.consecutive = self.consecutive.saturating_add(1);
                // A team can keep walking while oscillating between two
                // approaches. Opening stale exclusions only on idle misses it.
                let looping = matches!(self.timing, Timing::Flex)
                    && self.consecutive >= 4
                    && self.courier.stalled_at(a.turn_no);
                self.courier
                    .release_history(looping || a.turn_no < self.release_until);
            }
            let mut cmd = self.courier.decide(a, size, remaining);
            // Recover an empty, depleted expedition far outside the inner maze.
            // A successful delivery or live cargo prevents this extra recall.
            if matches!(self.timing, Timing::Relief)
                && !self.delivered
                && (1..=2).contains(&a.mice.len())
                && remaining >= 65
                && self.courier.stalled_at(a.turn_no)
                && a.mice.iter().all(|m| {
                    m.pocket.coins == 0 && {
                        let dx = m.position[0] - size[0] / 2;
                        let dy = m.position[1] - size[1] / 2;
                        dx * dx + dy * dy > (size[0] / 3).pow(2)
                    }
                })
            {
                cmd = TeamCmd {
                    recall: true,
                    ..Default::default()
                };
            }
            if flex && !a.mice.is_empty() && cmd.mice.is_empty() && !cmd.recall {
                self.idle = self.idle.saturating_add(1);
                if self.idle >= 3 {
                    self.release_until = a.turn_no.saturating_add(7);
                }
            } else {
                self.idle = 0;
            }
            cmd
        } else {
            self.customs.decide(a, Some(size))
        }
    }
}

#[cfg(test)]
#[path = "tide_audit.rs"]
mod audit;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult};
    const SIZE: P2 = [101, 101];
    fn squad(id: &str, turn: u32) -> Arena {
        Arena {
            round_id: "r1".into(),
            turn_no: turn,
            mice: (0..7)
                .map(|k| MouseDto {
                    id: format!("{id}{k}"),
                    hp: 100,
                    speed: 5,
                    position: [47 + k, 9],
                    facing: "down".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn relief_only_recalls_a_stranded_empty_pair_with_time_to_restart() {
        for (coins, left, recall) in [(0, 100, true), (1, 100, false), (0, 64, false)] {
            let mut bot = Tide::new(Timing::Relief);
            let mut a = squad("a", 1);
            bot.decide(&a, SIZE, 900);
            a.turn_no = 14;
            a.mice.truncate(2);
            a.mice[0].pocket.coins = coins;
            assert_eq!(bot.decide(&a, SIZE, left).recall, recall, "{coins} {left}");
        }
        let mut bot = Tide::new(Timing::Relief);
        bot.attempts = 3;
        assert!(!bot.send(264));
        assert!(bot.send(265));
        bot.delivered = true;
        assert!(bot.send(160));
    }

    #[test]
    fn only_a_loaded_completed_exit_closes_the_next_trip() {
        for (coins, completed, alive, goal, paid) in [
            (0, true, false, [50; 2], false),
            (7, false, false, [50; 2], false),
            (7, true, true, [50; 2], false),
            (7, true, false, [50, 51], false),
            (7, true, false, [50; 2], true),
        ] {
            let mut bot = Tide::new(Timing::UntilPaid);
            let mut a = squad("a", 1);
            a.mice[0].pocket.coins = coins;
            bot.decide(&a, SIZE, 900);
            a.turn_no = 2;
            let m = a.mice.remove(0);
            a.moves.push(MoveResult {
                mouse_id: m.id,
                position: goal,
                action: "move".into(),
                alive,
                completed,
                ..Default::default()
            });
            bot.decide(&a, SIZE, 899);
            assert!(bot.exploring); // never abandon survivors
            assert_eq!(bot.delivered, paid);
            bot.decide(&squad("b", 3), SIZE, 898);
            assert_eq!(bot.exploring, !paid);
        }
    }

    #[test]
    fn late_uses_exactly_one_fresh_squad_and_keeps_survivors_running() {
        let mut bot = Tide::new(Timing::Late);
        assert!(!bot.send(356));
        assert!(bot.send(355));
        assert!(bot.send(235));
        assert!(!bot.send(234));
        bot.decide(&squad("a", 1), SIZE, 900);
        bot.decide(&squad("a", 601), SIZE, 300);
        assert!(!bot.exploring());
        bot.decide(&squad("b", 602), SIZE, 299);
        assert!(bot.exploring());
        bot.decide(&squad("c", 642), SIZE, 259);
        assert!(!bot.exploring());
        assert_eq!(bot.attempts(), 1);
    }

    #[test]
    fn closing_modes_respect_a_delivery_and_never_cut_off_the_current_party() {
        for timing in [Timing::Cash, Timing::Finale] {
            let mut bot = Tide::new(timing);
            assert!(bot.send(210));
            assert!(!bot.send(209));
            bot.decide(&squad("a", 600), SIZE, 301);
            bot.delivered = true;
            assert_eq!(bot.send(300), matches!(timing, Timing::Finale));
            bot.decide(&squad("a", 700), SIZE, 201);
            assert!(bot.exploring);
            bot.decide(&squad("b", 701), SIZE, 200);
            assert!(!bot.exploring);
        }
    }

    #[test]
    fn closing_dispatch_uses_customs25_contact_while_old_freight_is_frozen() {
        // The same corridor as the Customs 2.5 contact regression.
        let mut a = squad("c", 850);
        a.cells = (396..=427).map(|x| [x, 18]).collect();
        a.mice.truncate(3);
        for (m, x) in a.mice.iter_mut().zip([410, 420, 425]) {
            m.position = [x, 18];
            m.facing = "left".into();
            m.dash_cooldown = 1;
        }
        a.enemy = vec![MouseDto {
            id: "target".into(),
            position: [399, 18],
            facing: "up".into(),
            hp: 100,
            seen_by: Some(vec!["c0".into()]),
            ..Default::default()
        }];
        let end = |timing| {
            let cmd = Tide::new(timing).decide(&a, [823; 2], 50);
            let scout = cmd.mice.iter().find(|c| c.id == "c0").unwrap();
            scout.path.as_ref().unwrap().last().unwrap()[0]
        };
        assert!(end(Timing::Ball(BallRule::Freight)) > 410);
        for policy in [Dispatch::Cache, Dispatch::Drive, Dispatch::Express] {
            assert!(end(Timing::Speed(policy)) <= 408);
        }
    }

    #[test]
    fn express_risks_a_late_trip_only_before_the_first_delivery() {
        let mut bot = Tide::new(Timing::Speed(Dispatch::Express));
        assert!(!bot.send(144));
        assert!(bot.send(145));
        bot.delivered = true;
        assert!(!bot.send(209));
        assert!(bot.send(210));
    }

    #[test]
    fn new_modes_keep_live_runs_and_agree_on_new_squad_deadlines() {
        for (mode, cutoff) in [
            (Timing::Speed(Dispatch::Drive), 145),
            (Timing::Drive26, 145),
            (Timing::Speed(Dispatch::Express), 145),
            (Timing::Speed(Dispatch::Lane), 210),
            (Timing::Speed(Dispatch::March), 210),
            (Timing::Medic, 210),
            (Timing::Trace, 210),
            (Timing::Window, 210),
            (Timing::Guide, 210),
            (Timing::Screen, 210),
            (Timing::Guard, 210),
            (Timing::Near, 210),
            (Timing::Ball(BallRule::Prism), 210),
            (Timing::Relay, 210),
            (Timing::Salvage, 210),
            (Timing::Shelter, 210),
            (Timing::Route, 210),
            (Timing::Supply, 210),
            (Timing::Open, 210),
            (Timing::Early, 310),
            (Timing::Open310, 310),
            (Timing::Route310, 310),
        ] {
            let mut bot = Tide::new(mode);
            bot.decide(&squad("a", 1), SIZE, cutoff);
            bot.decide(&squad("a", 2), SIZE, cutoff - 1);
            assert!(bot.exploring);
            bot.decide(&squad("b", 3), SIZE, cutoff - 2);
            assert!(!bot.exploring);
        }
    }

    #[test]
    fn gate_requires_a_short_start_and_a_slow_squad_and_only_launches_once() {
        let mut bot = Tide::new(Timing::Gate);
        let size = [823; 2];
        bot.decide(&squad("a", 1), size, 900);
        bot.active = 200;
        bot.completed = 110;
        assert!(!bot.send(430));
        bot.completed = 109;
        assert!(bot.send(430));
        assert!(!bot.send(429));
        bot.decide(&squad("b", 201), size, 700);
        assert!(!bot.exploring());
        let mut short = squad("c", 220);
        for m in &mut short.mice {
            m.position[0] += 360;
        }
        bot.decide(&short, size, 681);
        assert!(bot.exploring());
        bot.decide(&short, size, 130);
        assert!(bot.exploring());
        assert!(!bot.send(500));
    }

    #[test]
    fn bank_stops_after_two_and_resets() {
        let mut bot = Tide::new(Timing::Bank);
        bot.decide(&squad("a", 1), SIZE, 900);
        bot.decide(&squad("b", 180), SIZE, 721);
        assert!(bot.exploring);
        bot.decide(&squad("c", 350), SIZE, 551);
        assert!(!bot.exploring);
        assert_eq!(bot.attempts(), 2);
        let mut next = squad("d", 1);
        next.round_id = "r2".into();
        bot.decide(&next, SIZE, 900);
        assert!(bot.exploring);
        assert_eq!(bot.attempts(), 1);
    }

    #[test]
    fn weak_checks_pace_on_complete_observations_only() {
        let mut bot = Tide::new(Timing::Weak);
        bot.decide(&squad("a", 1), SIZE, 900);
        bot.decide(&squad("a", 5), SIZE, 896);
        assert_eq!(bot.active, 0);
        bot.active = 200;
        bot.completed = 98;
        assert!(!bot.send(240));
        bot.completed = 97;
        assert!(!bot.send(239));
        assert!(bot.send(240));
        bot.decide(&squad("a", 6), SIZE, 895);
        assert!(!bot.exploring);
        bot.decide(&squad("b", 7), SIZE, 894);
        assert!(bot.exploring);
        bot.decide(&squad("c", 8), SIZE, 893);
        assert!(!bot.exploring);
    }
}
