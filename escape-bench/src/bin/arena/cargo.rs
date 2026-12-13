//! Arena-only accounting. A coin can be dropped, recovered and carried again.
use super::{Fate, World};
use escape_bench::api::Arena;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Trace {
    runners: HashMap<String, u32>,
    // Simulator diagnostics only. None of these identities reach the planner.
    sightings: HashMap<usize, u32>,
    carriers: Vec<(String, [i32; 2])>,
    impacts: HashMap<String, (u32, &'static str, &'static str)>,
}

#[derive(Serialize)]
pub(super) struct Load {
    born: u32,
    coins: u32,
    outcome: &'static str,
    nearest: u32,
    ball_seen: &'static str,
    ball_contact: &'static str,
}

impl Trace {
    // Capture only courier mice, keeping minimum observed distance per life.
    pub(super) fn observe(&mut self, a: &Arena, side: i32) {
        for m in &a.mice {
            let d = m.position[0].abs_diff(side / 2) + m.position[1].abs_diff(side / 2);
            if let Some(nearest) = self.runners.get_mut(&m.id) {
                *nearest = (*nearest).min(d);
            } else {
                self.runners.insert(m.id.clone(), d);
            }
        }
    }

    pub(super) fn before(&mut self, a: &Arena, w: &World) {
        self.carriers.clear();
        self.carriers.extend(
            a.mice
                .iter()
                .filter(|m| m.pocket.coins > 0)
                .map(|m| (m.id.clone(), m.position)),
        );
        for b in a.traps.iter().filter(|b| b.kind == "ball") {
            for (i, ball) in w.balls.iter().enumerate() {
                if ball.pos == (b.position[0], b.position[1]) {
                    self.sightings.insert(i, w.turn);
                }
            }
        }
    }

    pub(super) fn impact(&mut self, event: &escape_bench::engine::Event, w: &World) {
        let Some((_, start)) = self.carriers.iter().find(|(id, _)| id == &event.mouse) else {
            return;
        };
        // In the calibrated profile a ball stops on impact and disarms.
        // Multiple balls stopping together cannot be identified uniquely.
        let mut candidates =
            w.balls.iter().enumerate().filter(|(_, b)| {
                b.pos == event.pos && b.active_from == event.turn + w.p.ball_rearm
            });
        let seen = match (candidates.next(), candidates.next()) {
            (Some((i, _)), None) if w.p.ball_stops_on_hit && w.p.ball_rearm > 0 => match self
                .sightings
                .get(&i)
                .map(|t| event.turn.saturating_sub(*t))
            {
                Some(0) => "visible",
                Some(1..=3) => "recent",
                Some(_) => "older",
                None => "unseen",
            },
            _ => "unknown",
        };
        let contact = if event.pos == (start[0], start[1]) {
            "start"
        } else {
            "path"
        };
        self.impacts
            .insert(event.mouse.clone(), (event.turn, seen, contact));
    }

    pub(super) fn finish(&self, w: &World, team: usize) -> Vec<Load> {
        let mut traps = HashMap::new();
        let mut deaths = HashMap::new();
        for e in w.events.iter().filter(|e| e.team == team) {
            let key = (e.mouse.as_str(), e.turn);
            match e.kind {
                "ball" | "hatch" => {
                    traps.insert(key, e.kind);
                }
                "death" => {
                    let cause = if e.value >= 0 {
                        "pvp"
                    } else {
                        traps.get(&key).copied().unwrap_or("other")
                    };
                    deaths.insert(e.mouse.as_str(), (e.turn, cause));
                }
                _ => {}
            }
        }
        let mut loads = Vec::new();
        for (i, m) in w.mice.iter().enumerate() {
            if m.team != team || m.coins == 0 {
                continue;
            }
            let Some(&nearest) = self.runners.get(&m.id) else {
                continue;
            };
            let outcome = match w.fate(i) {
                Fate::Dead => deaths[m.id.as_str()].1,
                Fate::Evacuated => "delivered",
                Fate::OnMap => "timeout",
                Fate::Recalled => "recall",
            };
            let (ball_seen, ball_contact) = match self.impacts.get(&m.id) {
                Some(&(turn, seen, contact))
                    if outcome == "ball" && turn == deaths[m.id.as_str()].0 =>
                {
                    (seen, contact)
                }
                _ if outcome == "ball" => ("unknown", "unknown"),
                _ => ("", ""),
            };
            loads.push(Load {
                ball_seen,
                ball_contact,
                born: m.spawned_at,
                coins: m.coins,
                outcome,
                nearest,
            });
        }
        loads
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use escape_bench::{api::MouseDto, engine::Event, map::generate, model::Rng, params::Params};

    #[test]
    fn only_observed_carriers_count_and_only_same_turn_traps_explain_death() {
        let p = Params::test_server_7x8();
        let g = generate(&p, &mut Rng::new(1));
        let mut w = World::new(p, g.grid, 123, "test".into());
        w.add_team("t0", "t0");
        assert!(w.spawn(0));
        let mut trace = Trace::default();
        let mut a = Arena::default();
        for (i, m) in w.mice.iter_mut().enumerate() {
            m.coins = (i + 1) as u32;
            if i < 6 {
                a.mice.push(MouseDto {
                    id: m.id.clone(),
                    position: [1, 4],
                    ..Default::default()
                });
            }
            m.alive = i >= 5;
        }
        trace.observe(&a, 11);
        a.mice[0].position = [5, 4];
        trace.observe(&a, 11);
        w.fates.insert(w.mice[3].id.clone(), Fate::Evacuated);
        w.fates.insert(w.mice[4].id.clone(), Fate::Recalled);
        for (i, turn, kind, value) in [
            (0, 2, "ball", -1),
            (0, 2, "death", -1),
            (1, 1, "hatch", -1),
            (1, 2, "death", -1),
            (2, 2, "ball", -1),
            (2, 2, "death", 0),
        ] {
            w.events.push(Event {
                turn,
                kind,
                team: 0,
                mouse: w.mice[i].id.clone(),
                pos: (0, 0),
                value,
            });
        }
        let loads = trace.finish(&w, 0);
        assert_eq!(loads[0].nearest, 1);
        assert_eq!(
            loads
                .iter()
                .map(|l| (l.coins, l.outcome))
                .collect::<Vec<_>>(),
            [
                (1, "ball"),
                (2, "other"),
                (3, "pvp"),
                (4, "delivered"),
                (5, "recall"),
                (6, "timeout")
            ]
        );
    }

    #[test]
    fn visibility_is_measured_before_impact_and_ambiguous_stops_stay_unknown() {
        use escape_bench::{
            api::BallDto,
            model::{Ball, Dir},
        };
        let p = Params::test_server_7x8();
        let g = generate(&p, &mut Rng::new(1));
        let mut w = World::new(p, g.grid, 123, "test".into());
        let mut a = Arena::default();
        let mut m = MouseDto {
            id: "runner".into(),
            position: [7, 3],
            ..Default::default()
        };
        m.pocket.coins = 4;
        a.mice.push(m);
        a.traps.push(BallDto {
            kind: "ball".into(),
            position: [1, 3],
            facing: "right".into(),
            active: true,
        });
        w.balls = vec![Ball {
            pos: (1, 3),
            dir: Dir::Right,
            active_from: 0,
        }];
        let mut trace = Trace::default();
        trace.before(&a, &w);
        for (delta, expected) in [(0, "visible"), (1, "recent"), (3, "recent"), (4, "older")] {
            let event = Event {
                turn: w.turn + delta,
                kind: "ball",
                team: 0,
                mouse: "runner".into(),
                pos: (7, 3),
                value: 0,
            };
            w.balls[0].pos = event.pos;
            w.balls[0].active_from = event.turn + w.p.ball_rearm;
            trace.impact(&event, &w);
            assert_eq!(trace.impacts["runner"], (event.turn, expected, "start"));
        }
        let event = Event {
            turn: w.turn + 5,
            kind: "ball",
            team: 0,
            mouse: "runner".into(),
            pos: (8, 3),
            value: 0,
        };
        w.balls[0].pos = event.pos;
        w.balls[0].active_from = event.turn + w.p.ball_rearm;
        w.balls.push(w.balls[0].clone());
        trace.impact(&event, &w);
        assert_eq!(trace.impacts["runner"], (event.turn, "unknown", "path"));
    }
}
