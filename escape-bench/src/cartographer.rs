//! Map reuse across expeditions. Keep collision detours short. Treat a
//! teleport inferred from a truncated order as a reusable trap, not a wall.
use super::*;

#[derive(Default)]
pub struct Cartographer {
    map: Courier2,
    trail: Option<Trail>,
    lattice: Option<Lattice>,
    progress: Option<(i32, u32)>,
}
// Learn the 4-cell pitch from distinct observed tiles, not inferred neighbours.
// The two mixed-parity blocks are connectors: never guess which ones are open.
#[derive(Default)]
struct Lattice {
    samples: [HashMap<P2, bool>; 2],
    checked: bool,
    floor_only: bool,
}

impl Lattice {
    fn predict(&self, map: &Courier2, p: P2) -> Option<u8> {
        let [cx, cy] = map.center();
        let r = map.radius(p);
        if r <= 7 || r >= cx - 26 || (r - (cx - 18) / 2).abs() <= 7 {
            return None;
        }
        let room = |d: i32| d.rem_euclid(4) < 2;
        match (room(p[0] - cx), room(p[1] - cy)) {
            (true, true) => Some(PASSAGE),
            (false, false) if !self.floor_only => Some(WALL),
            _ => None,
        }
    }

    fn learn(&mut self, map: &mut Courier2, a: &Arena) {
        if self.checked || map.side[0] != map.side[1] {
            return;
        }
        const N: usize = 24;
        for (positions, actual) in [(&a.cells, PASSAGE), (&a.walls, WALL)] {
            for &p in positions {
                if !map.inside(p) {
                    continue;
                }
                if let Some(guess) = self.predict(map, p) {
                    let sample = &mut self.samples[usize::from(guess == WALL)];
                    if sample.len() < N {
                        sample.insert(p, guess == actual);
                    }
                }
            }
        }
        let (samples, tolerance) = if self.floor_only {
            (&self.samples[..1], 0)
        } else {
            (&self.samples[..], 2)
        };
        if samples.iter().any(|s| s.len() < N) {
            return;
        }
        self.checked = true;
        if samples
            .iter()
            .any(|s| s.values().filter(|&&ok| !ok).count() > tolerance)
        {
            return;
        }
        // One pass per round. Guesses have no crossed flag and direct sight
        // or a failed move can still overwrite them in Courier2::observe.
        for y in 0..map.side[1] {
            for x in 0..map.side[0] {
                let p = [x, y];
                let i = map.idx(p);
                if map.cells[i].terrain == UNKNOWN {
                    if let Some(guess) = self.predict(map, p) {
                        map.cells[i].terrain = guess;
                    }
                }
            }
        }
    }
}

impl Cartographer {
    pub fn route24() -> Self {
        Self {
            lattice: Some(Lattice::default()),
            ..Self::default()
        }
    }

    // Field logs contain open corners even when the room lattice fits.
    // Infer only rooms, after 24 distinct observations without a mismatch.
    pub fn open24() -> Self {
        Self {
            lattice: Some(Lattice {
                floor_only: true,
                ..Default::default()
            }),
            ..Self::default()
        }
    }

    pub(crate) fn ball_rule(rule: BallRule) -> Self {
        let mut bot = Self::escorted(Escort::Screen);
        bot.map.balls.rule = Some(rule);
        bot
    }

    pub(crate) fn dispatch(policy: Dispatch) -> Self {
        let mut bot = Self::ball_rule(BallRule::Freight);
        bot.map.dispatch = Some(policy);
        bot
    }

    pub(crate) fn set_paid(&mut self, paid: bool) {
        self.map.paid = paid;
    }

    pub(crate) fn escorted(mode: Escort) -> Self {
        let mut bot = Self::routed(Trail::Trace);
        bot.map.guide.mode = Some(mode);
        bot
    }

    pub(crate) fn guide_stats(&self) -> Option<&GuideStats> {
        self.map.guide.mode.map(|_| &self.map.guide.stats)
    }

    pub(crate) fn routed(trail: Trail) -> Self {
        Self {
            trail: Some(trail),
            ..Self::route24()
        }
    }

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
        let reset = self.map.round != a.round_id || self.map.side != size;
        if reset {
            if let Some(lattice) = &mut self.lattice {
                *lattice = Lattice {
                    floor_only: lattice.floor_only,
                    ..Default::default()
                };
            }
        }
        if reset || a.mice.is_empty() {
            self.progress = None;
        } else {
            self.annotate(a);
        }
        let role = self.trail.map_or(Route::Atlas, Route::Trail);
        if self.trail == Some(Trail::Salvage) {
            if reset {
                self.map.init(a, size);
            }
            self.map.remember_spills(a);
        }
        self.map.supply_remaining = remaining;
        let cmd = self.map.plan(a, size, &[], |_| Some(role));
        if let Some(lattice) = &mut self.lattice {
            lattice.learn(&mut self.map, a);
        }
        let Some(r) = a.mice.iter().map(|m| self.map.radius(m.position)).min() else {
            return cmd;
        };
        let (best, since) = self.progress.get_or_insert((r, a.turn_no));
        if r < *best - 5 {
            *best = r;
            *since = a.turn_no;
        }
        let stalled = r > 25 && a.turn_no.saturating_sub(*since) >= 45;
        // Don't spend half an expedition crossing the outer maze with only
        // empty pockets when a full replacement can still reach the exit.
        let empty = self.map.dispatch == Some(Dispatch::March)
            && remaining >= 245
            && r * 2 > size[0] / 2
            && a.mice.iter().all(|m| m.pocket.coins == 0);
        if a.mice.len() <= 2 && remaining > 220 && (stalled || empty) {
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

    fn evidence() -> Arena {
        let mut a = Arena {
            round_id: "one".into(),
            ..Default::default()
        };
        for x in 80..104 {
            for y in 116..124 {
                match (x % 4 < 2, y % 4 < 2) {
                    (true, true) => a.cells.push([x, y]),
                    (false, false) => a.walls.push([x, y]),
                    _ => {}
                }
            }
        }
        a
    }

    #[test]
    fn route24_leaves_connectors_unknown_and_resets_the_inference() {
        let mut bot = Cartographer::route24();
        let mut a = evidence();
        let size = [257; 2];
        bot.decide(&a, size, 900);
        let terrain = |bot: &Cartographer, p| bot.map.cells[bot.map.idx(p)].terrain;
        assert_eq!(terrain(&bot, [160, 128]), PASSAGE);
        assert_eq!(terrain(&bot, [162, 130]), WALL);
        assert_eq!(terrain(&bot, [162, 128]), UNKNOWN);
        assert_eq!(terrain(&bot, [128, 128]), UNKNOWN);
        assert!(!bot.map.cells[bot.map.idx([160, 128])].crossed);
        a.cells = vec![[162, 130]];
        a.walls = vec![[160, 128]];
        bot.decide(&a, size, 899);
        assert_eq!(terrain(&bot, [162, 130]), PASSAGE);
        assert_eq!(terrain(&bot, [160, 128]), WALL);
        a.round_id = "two".into();
        a.cells.clear();
        a.walls.clear();
        bot.decide(&a, size, 900);
        assert_eq!(terrain(&bot, [160, 128]), UNKNOWN);
        assert!(!bot.lattice.unwrap().checked);
    }

    #[test]
    fn route24_rejects_misaligned_maps_and_default_is_unchanged() {
        let mut a = evidence();
        for mut bot in [Cartographer::default(), Cartographer::route24()] {
            if bot.lattice.is_some() {
                std::mem::swap(&mut a.cells, &mut a.walls);
            }
            bot.decide(&a, [257; 2], 900);
            assert_eq!(bot.map.cells[bot.map.idx([160, 128])].terrain, UNKNOWN);
        }
    }

    #[test]
    fn open24_requires_clean_floor_samples_and_leaves_corners_unknown() {
        let mut a = evidence();
        let mut bot = Cartographer::open24();
        let floor = [160, 128];
        let corner = [162, 130];
        // Exactly 24 expected floor cells away from the excluded middle ring.
        a.cells = (96..108)
            .flat_map(|x| (120..128).map(move |y| [x, y]))
            .filter(|[x, y]| x % 4 < 2 && y % 4 < 2)
            .collect();
        let sample = a.cells.pop().unwrap();
        assert_eq!(a.cells.len(), 23);
        a.walls = vec![sample];
        bot.decide(&a, [257; 2], 900);
        assert!(bot.lattice.as_ref().unwrap().checked);
        assert_eq!(bot.map.cells[bot.map.idx(floor)].terrain, UNKNOWN);
        a.round_id = "clean".into();
        a.walls.clear();
        a.cells.push(sample);
        bot.decide(&a, [257; 2], 900);
        assert_eq!(bot.map.cells[bot.map.idx(floor)].terrain, PASSAGE);
        assert_eq!(bot.map.cells[bot.map.idx(corner)].terrain, UNKNOWN);
    }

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

#[cfg(test)]
#[path = "courier2/guide_tests.rs"]
mod guide_tests;
