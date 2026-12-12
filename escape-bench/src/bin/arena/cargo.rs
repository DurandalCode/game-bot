//! Arena-only accounting. A coin can be dropped, recovered and carried again.
use super::{Fate, World};
use escape_bench::api::Arena;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Trace {
    runners: HashMap<String, u32>,
}

#[derive(Serialize)]
pub(super) struct Load {
    born: u32,
    coins: u32,
    outcome: &'static str,
    nearest: u32,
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
                    deaths.insert(e.mouse.as_str(), cause);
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
                Fate::Dead => deaths[m.id.as_str()],
                Fate::Evacuated => "delivered",
                Fate::OnMap => "timeout",
                Fate::Recalled => "recall",
            };
            loads.push(Load {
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
}
