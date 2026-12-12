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
    fallback: bool,
    inner: Option<HashMap<P2, bool>>,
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
        if map.side[0] != map.side[1] {
            return;
        }
        const N: usize = 24;
        if self.checked {
            // One fresh sample after rejecting the rim corners. A passage
            // contradicts the assumption that all inner corners are walls.
            let Some(mut sample) = self.inner.take() else {
                return;
            };
            for (positions, is_wall) in [(&a.cells, false), (&a.walls, true)] {
                for &p in positions {
                    if sample.len() < N
                        && map.inside(p)
                        && map.radius(p) < 365
                        && !self.samples[1].contains_key(&p)
                        && self.predict(map, p) == Some(WALL)
                    {
                        sample.insert(p, is_wall);
                    }
                }
            }
            if sample.len() < N {
                self.inner = Some(sample);
            } else if sample.values().all(|&ok| ok) {
                self.fill_unknown(map, Some(WALL));
            }
            return;
        }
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
        if self.fallback {
            if self.samples[0].values().any(|&ok| !ok) {
                return;
            }
            if self.samples[1].values().filter(|&&ok| !ok).count() > tolerance {
                // Exclude the *entire* deciding frame, not just its first
                // 24 corners. A duplicate frame cannot validate a new region.
                self.samples[1].extend(a.cells.iter().chain(&a.walls).map(|&p| (p, false)));
                self.inner = Some(HashMap::new());
                self.fill_unknown(map, Some(PASSAGE));
                return;
            }
        }
        if samples
            .iter()
            .any(|s| s.values().filter(|&&ok| !ok).count() > tolerance)
        {
            return;
        }
        self.fill_unknown(map, None);
    }

    // After rejecting rim corners, restrict new wall guesses to r < 365.
    // Guesses never imply a safe crossing. Direct sight can overwrite them.
    fn fill_unknown(&self, map: &mut Courier2, only: Option<u8>) {
        for y in 0..map.side[1] {
            for x in 0..map.side[0] {
                let p = [x, y];
                let i = map.idx(p);
                if map.cells[i].terrain == UNKNOWN {
                    if let Some(guess) = self.predict(map, p) {
                        if only.is_none_or(|kind| kind == guess)
                            && (only != Some(WALL) || map.radius(p) < 365)
                        {
                            map.cells[i].terrain = guess;
                        }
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

    pub(crate) fn reflect() -> Self {
        let mut bot = Self::dispatch(Dispatch::Topup);
        bot.map.balls.rule = Some(BallRule::Reflect);
        bot
    }

    pub(crate) fn dispatch(policy: Dispatch) -> Self {
        let mut bot = Self::ball_rule(BallRule::Freight);
        bot.map.dispatch = Some(policy);
        bot
    }

    // A real rim can have open corners while the 4-cell room pitch holds.
    pub(crate) fn fallback(policy: Dispatch) -> Self {
        let mut bot = Self::dispatch(policy);
        bot.lattice = Some(Lattice {
            fallback: true,
            ..Default::default()
        });
        bot
    }

    pub(crate) fn pilot() -> Self {
        let mut bot = Self::fallback(Dispatch::Beacon);
        bot.map.balls.rule = Some(BallRule::Reflect);
        bot
    }

    pub(crate) fn porter() -> Self {
        let mut bot = Self::pilot();
        bot.map.avoid_loops = true;
        bot
    }

    pub(crate) fn spacing() -> Self {
        let mut bot = Self::porter();
        bot.map.spacing = true;
        bot
    }

    pub(crate) fn stalled_at(&self, now: u32) -> bool {
        self.progress
            .is_some_and(|(_, since)| now.saturating_sub(since) >= 12)
    }

    pub(crate) fn release_history(&mut self, release: bool) {
        if self.map.balls.rule == Some(BallRule::Reflect) {
            self.map.balls.release = release;
            return;
        }
        self.map.balls.rule = Some(if release {
            BallRule::Ferry
        } else {
            BallRule::Freight
        });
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

    #[cfg(test)]
    pub(crate) fn recorded_paths(&mut self, orders: &[MouseCmd]) {
        self.map.orders.clear();
        for m in orders {
            if let Some(path) = &m.path {
                self.map.orders.insert(m.id.clone(), path.clone());
            }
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
                    fallback: lattice.fallback,
                    ..Default::default()
                };
            }
        }
        if reset || a.mice.is_empty() {
            self.progress = None;
        } else {
            self.annotate(a);
        }
        // A moving party can also circle a short historical lane. Limit
        // exclusions to current danger until radial progress resumes.
        if self.map.balls.rule == Some(BallRule::Reflect)
            && self.map.dispatch == Some(Dispatch::Beacon)
            && self
                .progress
                .is_some_and(|(_, since)| a.turn_no.saturating_sub(since) >= 12)
        {
            self.map.balls.release = true;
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
        let valuable = self.map.dispatch == Some(Dispatch::Rescue)
            && a.mice
                .iter()
                .any(|m| m.pocket.coins >= 4 && self.map.radius(m.position) <= size[0] / 4);
        let patience = if valuable { 90 } else { 45 };
        let stalled = r > 25 && a.turn_no.saturating_sub(*since) >= patience;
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

    #[test]
    fn pilot_keeps_hatch_and_reflection_evidence_during_recovery() {
        for (dt, loss, infer) in [(1, 50, true), (2, 50, false), (1, 75, false)] {
            let mut bot = Cartographer::pilot();
            let mut a = crate::courier2::tests::frame();
            let first = bot.decide(&a, [11; 2], 300);
            let path = first.mice[0].path.as_ref().unwrap();
            let pos = path[0];
            a.turn_no += dt;
            a.mice[0].hp -= loss;
            a.mice[0].position = pos;
            a.moves.push(MoveResult {
                action: "move".into(),
                mouse_id: "c".into(),
                position: pos,
                reason: "trap".into(),
                steps: 1,
                requested: path.len() as u32,
                alive: true,
                ..Default::default()
            });
            bot.release_history(true);
            bot.decide(&a, [11; 2], 299);
            assert!(bot.map.balls.rule == Some(BallRule::Reflect));
            assert!(bot.map.balls.lane_blocked(12, 11, 0, 5));
            assert!(!bot.map.balls.lane_blocked(11, 11, 0, 5));
            let idx = bot.map.idx(pos);
            assert_eq!(bot.map.cells[idx].hatch, if infer { 15 } else { 0 });
            a.mice.clear();
            a.moves.clear();
            a.turn_no += 5;
            bot.decide(&a, [11; 2], 294);
            assert_eq!(bot.map.cells[idx].hatch, if infer { 15 } else { 0 });
            a.round_id.push('2');
            bot.decide(&a, [11; 2], 294);
            assert_eq!(bot.map.cells[idx].hatch, 0);
        }
    }

    #[test]
    fn only_the_collector_ignores_the_leftover() {
        for bot in [
            Cartographer::fallback(Dispatch::Rescue),
            Cartographer::porter(),
        ] {
            check_leftover(bot);
        }
    }

    fn check_leftover(mut bot: Cartographer) {
        use crate::api::BagDto;
        let mut a = Arena {
            round_id: "bag".into(),
            turn_no: 1,
            mice: vec![MouseDto {
                id: "courier".into(),
                hp: 100,
                speed: 8,
                position: [10, 15],
                ..Default::default()
            }],
            cells: vec![[10, 15], [11, 15]],
            bags: vec![BagDto {
                position: [10, 15],
                armor: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        bot.decide(&a, [31; 2], 800);
        a.turn_no += 1;
        a.mice[0].position = [11, 15];
        a.bags.clear();
        a.cells = vec![[11, 15]];
        // Only the lingering bag behind and a forward frontier are available.
        a.walls = vec![[11, 14], [11, 16], [10, 14], [10, 16], [9, 15]];
        let cmd = bot.decide(&a, [31; 2], 799);
        assert_ne!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&[10, 15]));
        a.turn_no += 1;
        a.mice[0].id = "other".into();
        let other = bot.decide(&a, [31; 2], 798);
        assert_eq!(other.mice[0].path.as_ref().unwrap().last(), Some(&[10, 15]));
        a.turn_no += 1;
        a.cells.push([10, 15]);
        bot.decide(&a, [31; 2], 797);
        assert!(bot.map.inspected.is_empty());
    }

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
    fn fallback_keeps_clean_rooms_and_requires_new_inner_corner_evidence() {
        let mut bot = Cartographer::fallback(Dispatch::Topup);
        let mut a = evidence();
        let size = [823; 2];
        // Translate evidence from [128,128] to [411,411] without changing
        // its phase relative to the centre.
        for p in a.cells.iter_mut().chain(&mut a.walls) {
            *p = p.map(|x| x + 283);
        }
        a.cells.extend(a.walls.drain(..3));
        let terrain = |bot: &Cartographer, p| bot.map.cells[bot.map.idx(p)].terrain;
        bot.decide(&a, size, 900);
        assert_eq!(terrain(&bot, [443, 411]), PASSAGE);
        assert_eq!(terrain(&bot, [445, 413]), UNKNOWN);
        bot.decide(&a, size, 899);
        assert_eq!(terrain(&bot, [445, 413]), UNKNOWN);

        // A second clean set of 24 *different* corners is enough inside.
        a.cells.clear();
        a.walls = (480..504)
            .flat_map(|x| (410..418).map(move |y| [x, y]))
            .filter(|[x, y]| (x - 411i32).rem_euclid(4) >= 2 && (y - 411i32).rem_euclid(4) >= 2)
            .collect();
        let sample = a.walls.pop().unwrap();
        assert_eq!(a.walls.len(), 47);
        a.walls.truncate(23);
        bot.decide(&a, size, 898);
        assert_eq!(terrain(&bot, [445, 413]), UNKNOWN);
        a.walls.push(sample);
        bot.decide(&a, size, 897);
        assert_eq!(terrain(&bot, [445, 413]), WALL);
        assert_eq!(terrain(&bot, [781, 413]), UNKNOWN);

        // A single bad room in the new round disables all inference.
        a = evidence();
        let bad = a.cells.remove(0);
        a.cells.truncate(23);
        a.walls.push(bad);
        a.round_id = "two".into();
        bot.decide(&a, [257; 2], 900);
        assert_eq!(terrain(&bot, [160, 128]), UNKNOWN);
        assert_eq!(terrain(&bot, [162, 130]), UNKNOWN);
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
