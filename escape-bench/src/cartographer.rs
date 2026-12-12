//! Map reuse across expeditions. Keep collision detours short. Treat a
//! teleport inferred from a truncated order as a reusable trap, not a wall.
use super::*;

#[derive(Default)]
pub struct Cartographer {
    map: Courier2,
    trail: Option<Trail>,
    progress: Option<(i32, u32)>,
}
impl Cartographer {
    pub(crate) fn trail(trail: Trail) -> Self {
        Self {
            trail: Some(trail),
            ..Self::default()
        }
    }

    fn annotate(&mut self, a: &Arena) {
        if self.map.last.and_then(|t| t.checked_add(1)) != Some(a.turn_no) {
            return;
        }
        for r in &a.moves {
            let Some(path) = self.map.orders.get(&r.mouse_id) else {
                continue;
            };
            if r.action != "move" || r.requested as usize != path.len() {
                continue;
            }
            if r.reason == "collision" && r.steps == 0 && !path.is_empty() {
                let i = self.map.idx(path[0]);
                // Reuse the short exclusion timer. Never shorten a ball warning.
                self.map.cells[i].lane = self.map.cells[i]
                    .lane
                    .max(a.turn_no.saturating_sub(3).max(1));
            } else if r.reason == "teleport" && r.steps > 0 && r.steps <= r.requested {
                let i = self.map.idx(path[r.steps as usize - 1]);
                self.map.cells[i].hatch = a.turn_no.saturating_add(4);
            }
        }
    }

    pub fn decide(&mut self, a: &Arena, size: P2, remaining: u32) -> TeamCmd {
        if size.iter().any(|v| !(3..=2048).contains(v))
            || a.mice
                .iter()
                .any(|m| (0..2).any(|k| !(0..size[k]).contains(&m.position[k])))
        {
            return TeamCmd::default();
        }
        if self.map.round != a.round_id || self.map.side != size || a.mice.is_empty() {
            self.progress = None;
        } else {
            self.annotate(a);
        }
        let role = self.trail.map_or(Route::Atlas, Route::Trail);
        let cmd = self.map.plan(a, size, &[], |_| Some(role));
        let Some(r) = a.mice.iter().map(|m| self.map.radius(m.position)).min() else {
            return cmd;
        };
        let (best, since) = self.progress.get_or_insert((r, a.turn_no));
        if r < *best - 5 {
            *best = r;
            *since = a.turn_no;
        }
        if a.mice.len() <= 2 && remaining > 220 && r > 25 && a.turn_no.saturating_sub(*since) >= 45
        {
            self.map.orders.clear();
            return TeamCmd {
                recall: true,
                ..Default::default()
            };
        }
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MoveResult;

    #[test]
    fn teleport_marks_trigger_not_destination() {
        let mut a = Arena {
            round_id: "test".into(),
            turn_no: 5,
            ..Default::default()
        };
        let mut bot = Cartographer::default();
        bot.map.init(&a, [101; 2]);
        bot.map.last = Some(4);
        bot.map
            .orders
            .insert("x".into(), vec![[1, 2], [1, 3], [1, 4]]);
        a.moves.push(MoveResult {
            mouse_id: "x".into(),
            action: "move".into(),
            requested: 3,
            steps: 2,
            reason: "teleport".into(),
            position: [33, 42],
            ..Default::default()
        });
        bot.annotate(&a);
        assert_eq!(bot.map.cells[bot.map.idx([1, 3])].hatch, 9);
        assert_eq!(bot.map.cells[bot.map.idx([33, 42])].hatch, 0);
    }

    #[test]
    fn recall_only_stalled_small_squads_with_time_to_restart() {
        let mut a = Arena {
            round_id: "test".into(),
            turn_no: 1,
            ..Default::default()
        };
        a.mice.push(MouseDto {
            id: "x".into(),
            position: [2, 2],
            hp: 100,
            speed: 5,
            ..Default::default()
        });
        let mut bot = Cartographer::default();
        assert!(!bot.decide(&a, [101; 2], 900).recall);
        a.turn_no = 60;
        assert!(!bot.decide(&a, [101; 2], 200).recall);
        assert!(bot.decide(&a, [101; 2], 800).recall);
        a.mice[0].position = [45, 45];
        assert!(!bot.decide(&a, [101; 2], 799).recall);
    }
}
