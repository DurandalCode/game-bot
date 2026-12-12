//! 3D snake: the first mechanic, ported from `game_bot.arena` and friends.
//!
//! Tick semantics follow `Arena.advance` exactly: all snakes move at once;
//! walls, obstacles, cells occupied at the start of the tick (tails included)
//! and shared targets are collisions; a collision empties the body, subtracts
//! the penalty (floor 0) and schedules a respawn; food grows the body.

pub mod geometry;
pub mod motion;
pub mod report;
pub mod rules;
pub mod scenarios;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

use anyhow::{bail, Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::geom::{
    ball_offsets, cell_count, destination, direction, distance, inside, linear, pjson, FreeIndex,
    Point, Size, DIRECTIONS,
};
use crate::mechanic::{GameState, MatchConfig, Mechanic, RuleChange, TickResolution};
use crate::pyrand::PyRandom;
use geometry::{FoodMap, Layout};
use motion::Motion;
use rules::{canonical_patch, RuleSet};

pub struct SnakeMechanic;

impl Mechanic for SnakeMechanic {
    fn id(&self) -> &'static str {
        "snake3d"
    }

    fn describe(&self) -> &'static str {
        "Local 3D snake (game_bot.arena rules): sparse large maps and exact Python-compatible layouts"
    }

    fn create(&self, config: &MatchConfig) -> Result<Box<dyn GameState>> {
        Ok(Box::new(SnakeGame::create(config)?))
    }
}

#[derive(Clone, Debug)]
pub struct Snake {
    pub name: String,
    pub body: VecDeque<Point>,
    pub points: i64,
    pub collisions: u32,
    pub respawn_tick: u32,
}

pub struct SnakeGame {
    pub match_id: String,
    pub seed: i128,
    pub turns: u32,
    pub tick: u32,
    pub observed_tick: i64,
    pub size: Size,
    pub rules: RuleSet,
    pub public_rules: RuleSet,
    pub rule_revision: u32,
    pub public_rule_revision: u32,
    pub last_rule_change: Option<Value>,
    pub last_public_rule_change: Option<Value>,
    pub scheduled: BTreeMap<u32, RuleChange>,
    pub snakes: Vec<Snake>,
    index: HashMap<String, usize>,
    pub obstacles: HashSet<Point>,
    pub food: FoodMap,
    pub food_count: usize,
    pub lives: Option<u32>,
    pub rng: PyRandom,
    pub layout: Layout,
    pub motion: Option<Motion>,
    pub radius: i32,
    view_ball: Vec<Point>,
    pub scenario: Value,
    pub shuffled: bool,
    fingerprint: String,
}

fn opt_i64(options: &Map<String, Value>, key: &str) -> Option<i64> {
    options.get(key).and_then(Value::as_i64)
}

fn opt_str<'a>(options: &'a Map<String, Value>, key: &str, default: &'a str) -> &'a str {
    options.get(key).and_then(Value::as_str).unwrap_or(default)
}

fn parse_size(v: Option<&Value>, default: Size) -> Result<Size> {
    match v {
        None => Ok(default),
        Some(v) => {
            let p = crate::geom::parse_point(v).context("size must be [x, y, z]")?;
            if p.iter().any(|c| *c <= 0) {
                bail!("size must be positive");
            }
            Ok(p)
        }
    }
}

impl SnakeGame {
    /// Options (all optional):
    /// `layout`: `sparse` (default) | `py-arena` | `py-shared` | `py-large`;
    /// `size`, `obstacles`, `food`, `lives`, `seat`, `spawns` ({name: [x,y,z]}),
    /// `hotspot_share`, `hotspot_radius`, `clearance`, `visibility_radius`;
    /// `rule_scenario` (`fixed`, `hidden`, `announced`, `wrap`, `apples-and-collisions`),
    /// `shuffle_rules`, `rules` (initial rule set), `schedule` (list of rule changes),
    /// `motion` (`movement` | `movement-compound`), `motion_changed` (default true).
    pub fn create(config: &MatchConfig) -> Result<Self> {
        let o = &config.options;
        let names = &config.participants;
        if names.is_empty() {
            bail!("a match needs at least one participant");
        }
        let unique: HashSet<&String> = names.iter().collect();
        if unique.len() != names.len() {
            bail!("participant names must be unique");
        }
        let layout_name = opt_str(o, "layout", "sparse");
        let seed = config.seed;
        let turns = config.turns;
        let mut rng = PyRandom::new(seed);
        let mut obstacles;
        let food = FoodMap::new();
        let size;
        let mut seats: Vec<Point>;
        let food_count;
        let lives;
        let layout;
        match layout_name {
            "py-arena" => {
                size = parse_size(o.get("size"), [16, 16, 6])?;
                seats = match o.get("spawns") {
                    Some(Value::Object(map)) => names
                        .iter()
                        .map(|n| {
                            map.get(n)
                                .and_then(crate::geom::parse_point)
                                .context("missing spawn")
                        })
                        .collect::<Result<_>>()?,
                    _ => {
                        let seat = opt_i64(o, "seat").unwrap_or(0) as usize;
                        (0..names.len())
                            .map(|slot| geometry::SEATS16[(slot + seat) % 4])
                            .collect()
                    }
                };
                obstacles = geometry::py_obstacles(
                    &mut rng,
                    size,
                    &seats,
                    opt_i64(o, "obstacles").unwrap_or(55) as usize,
                );
                food_count = opt_i64(o, "food").unwrap_or(18) as usize;
                lives = opt_i64(o, "lives").map(|v| v as u32);
                layout = Layout::PyArena;
            }
            "py-shared" => {
                size = [32, 32, 8];
                let spawn_points = geometry::shared_spawn_points(seed);
                let original = names.len().min(24);
                seats = spawn_points[..original].to_vec();
                obstacles = geometry::py_obstacles(
                    &mut rng,
                    size,
                    &seats,
                    opt_i64(o, "obstacles").unwrap_or(220) as usize,
                );
                food_count = opt_i64(o, "food").unwrap_or(96) as usize;
                lives = Some(opt_i64(o, "lives").unwrap_or(8) as u32);
                let feeding = geometry::ball_cells(&geometry::SHARED_CENTERS, 6, size);
                layout = Layout::PyShared { feeding };
            }
            "py-large" => {
                size = [64, 64, 12];
                let centers = geometry::large_centers();
                let mut slots = centers.clone();
                PyRandom::new(seed ^ 101).shuffle(&mut slots);
                if names.len() != 24 {
                    bail!("py-large needs exactly 24 participants");
                }
                seats = slots.clone();
                let mut hotspots: Vec<Point> = geometry::ball_cells(&centers, 7, size)
                    .into_iter()
                    .collect();
                hotspots.sort();
                // Arena.__init__ with obstacle_count=0 and food_count=0 consumes no randomness.
                let mut excluded: Vec<u64> = geometry::ball_cells(&slots, 2, size)
                    .into_iter()
                    .map(|p| linear(p, size))
                    .collect();
                excluded.sort_unstable();
                let index = FreeIndex {
                    size,
                    blocked: &excluded,
                };
                obstacles = rng
                    .sample_indices(index.len() as usize, 384)
                    .into_iter()
                    .map(|k| index.nth(k as u64))
                    .collect();
                food_count = 192;
                lives = Some(8);
                layout = Layout::PyLarge {
                    hotspots,
                    cells_total: cell_count(size),
                };
            }
            "sparse" => {
                size = parse_size(o.get("size"), [300, 300, 90])?;
                let mut centers = geometry::sparse_centers(size, names.len());
                if centers.len() < names.len() {
                    bail!("map too small for {} seats", names.len());
                }
                PyRandom::new(seed ^ 101).shuffle(&mut centers);
                seats = centers.clone();
                let cells = cell_count(size) as f64;
                let default_obstacles = (cells * 384.0 / (64.0 * 64.0 * 12.0)).round() as i64;
                let clearance = opt_i64(o, "clearance").unwrap_or(2) as i32;
                obstacles = geometry::sparse_obstacles(
                    &mut rng,
                    size,
                    &seats,
                    opt_i64(o, "obstacles").unwrap_or(default_obstacles) as usize,
                    clearance,
                );
                food_count = opt_i64(o, "food").unwrap_or(16 * names.len() as i64) as usize;
                lives = match o.get("lives") {
                    Some(Value::Null) => None,
                    Some(v) => v.as_i64().map(|v| v as u32),
                    None => Some(8),
                };
                let radius = opt_i64(o, "hotspot_radius").unwrap_or(7) as i32;
                let share = o
                    .get("hotspot_share")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.72);
                layout = Layout::Sparse {
                    centers,
                    hotspot: ball_offsets(radius),
                    share,
                };
            }
            other => bail!("unknown snake layout {other}"),
        }
        for s in &seats {
            if !inside(*s, size) {
                bail!("seat {s:?} is outside the map");
            }
        }
        // Extra participants on the shared layout (Python adds them without randomness).
        if let Layout::PyShared { .. } = layout {
            if names.len() > 24 {
                let pts = geometry::shared_spawn_points(seed);
                let mut additional: Vec<Point> = pts[24..].to_vec();
                for y in [4, 12, 20, 27] {
                    for x in [4, 12, 20, 27] {
                        additional.push([x, y, 3]);
                    }
                }
                let blocked: HashSet<Point> =
                    seats.iter().chain(obstacles.iter()).copied().collect();
                let extra: Vec<Point> = additional
                    .into_iter()
                    .filter(|p| !blocked.contains(p))
                    .take(names.len() - 24)
                    .collect();
                seats.extend(extra);
            }
        }
        if seats.len() < names.len() {
            bail!("not enough seats");
        }
        obstacles.retain(|p| inside(*p, size));
        let snakes: Vec<Snake> = names
            .iter()
            .zip(&seats)
            .map(|(n, p)| Snake {
                name: n.clone(),
                body: VecDeque::from([*p]),
                points: 0,
                collisions: 0,
                respawn_tick: 0,
            })
            .collect();
        let index = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let radius = opt_i64(o, "visibility_radius").unwrap_or(8) as i32;
        let initial_rules = match o.get("rules") {
            Some(v) if !v.is_null() => RuleSet::from_json(v)?,
            _ => RuleSet::default(),
        };
        let motion = match o.get("motion").and_then(Value::as_str) {
            None | Some("none") => None,
            Some(kind @ ("movement" | "movement-compound")) => {
                let compound = kind == "movement-compound";
                let changed = o
                    .get("motion_changed")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Some(
                    if cell_count(size) <= 2_000_000 && !matches!(layout, Layout::Sparse { .. }) {
                        Motion::python(seed, turns, size, compound, changed)
                    } else {
                        Motion::hashed(seed, turns, compound, changed)
                    },
                )
            }
            Some(other) => bail!("unknown motion {other}"),
        };
        let mut game = SnakeGame {
            match_id: config.match_id.clone(),
            seed,
            turns,
            tick: 0,
            observed_tick: -1,
            size,
            rules: initial_rules.clone(),
            public_rules: initial_rules,
            rule_revision: 0,
            public_rule_revision: 0,
            last_rule_change: None,
            last_public_rule_change: None,
            scheduled: BTreeMap::new(),
            snakes,
            index,
            obstacles,
            food,
            food_count,
            lives,
            rng,
            layout,
            motion,
            radius,
            view_ball: ball_offsets(radius),
            scenario: Value::Null,
            shuffled: false,
            fingerprint: String::new(),
        };
        game.replenish(&mut Vec::new());
        let scenario = opt_str(o, "rule_scenario", "fixed").to_string();
        let shuffle = o
            .get("shuffle_rules")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let changes = match scenario.as_str() {
            "fixed" | "none" => vec![],
            "hidden" | "announced" => scenarios::base_arena(&scenario, turns)?,
            "wrap" | "apples-and-collisions" => {
                scenarios::shared_arena(&scenario, turns, seed, shuffle)?
            }
            other => bail!("unknown rule scenario {other}"),
        };
        game.scenario = json!(scenario);
        game.shuffled = shuffle;
        for change in changes {
            game.schedule(change)?;
        }
        if let Some(extra) = o.get("schedule") {
            for change in scenarios::parse_schedule(extra)? {
                game.schedule(change)?;
            }
        }
        game.fingerprint = game.compute_fingerprint();
        Ok(game)
    }

    pub fn snake(&self, name: &str) -> Option<&Snake> {
        self.index.get(name).map(|i| &self.snakes[*i])
    }

    pub fn occupied(&self) -> HashSet<Point> {
        self.snakes
            .iter()
            .flat_map(|s| s.body.iter().copied())
            .collect()
    }

    fn blocked_sorted(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self
            .obstacles
            .iter()
            .chain(self.food.keys())
            .chain(self.snakes.iter().flat_map(|s| s.body.iter()))
            .map(|p| linear(*p, self.size))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn is_blocked(&self, p: &Point, occupied: &HashSet<Point>) -> bool {
        self.obstacles.contains(p) || self.food.contains_key(p) || occupied.contains(p)
    }

    /// Pick a free cell for a respawn. Python layouts use `choice(free_cells())`;
    /// the sparse layout draws coordinates directly and checks occupancy.
    fn respawn_cell(&mut self) -> Option<Point> {
        match self.layout {
            Layout::Sparse { .. } => {
                let occupied = self.occupied();
                for _ in 0..100_000 {
                    let p = geometry::random_cell(&mut self.rng, self.size);
                    if !self.is_blocked(&p, &occupied) {
                        return Some(p);
                    }
                }
                let blocked = self.blocked_sorted();
                let index = FreeIndex {
                    size: self.size,
                    blocked: &blocked,
                };
                if index.is_empty() {
                    return None;
                }
                let k = self.rng.randbelow(index.len());
                Some(index.nth(k))
            }
            _ => {
                let blocked = self.blocked_sorted();
                let index = FreeIndex {
                    size: self.size,
                    blocked: &blocked,
                };
                if index.is_empty() {
                    return None;
                }
                let k = self.rng.randbelow(index.len());
                Some(index.nth(k))
            }
        }
    }

    pub fn replenish(&mut self, spawned: &mut Vec<Point>) {
        let missing = self.food_count.saturating_sub(self.food.len());
        if missing == 0 {
            return;
        }
        match &self.layout {
            Layout::PyArena => {
                let blocked = self.blocked_sorted();
                let index = FreeIndex {
                    size: self.size,
                    blocked: &blocked,
                };
                let n = index.len() as usize;
                let picks: Vec<Point> = self
                    .rng
                    .sample_indices(n, missing.min(n))
                    .into_iter()
                    .map(|k| index.nth(k as u64))
                    .collect();
                for p in picks {
                    let kind = geometry::food_kind(&mut self.rng);
                    self.food.insert(p, kind);
                    spawned.push(p);
                }
            }
            Layout::PyShared { feeding } => {
                let mut blocked: HashSet<Point> = self.occupied();
                blocked.extend(self.obstacles.iter().copied());
                blocked.extend(self.food.keys().copied());
                let free = geometry::free_list(self.size, &blocked);
                let hotspots: Vec<Point> = free
                    .iter()
                    .copied()
                    .filter(|p| feeding.contains(p))
                    .collect();
                let clustered = self.food.keys().filter(|p| feeding.contains(*p)).count();
                let count = missing
                    .min(hotspots.len())
                    .min(60usize.saturating_sub(clustered));
                let mut chosen: Vec<Point> = self
                    .rng
                    .sample_indices(hotspots.len(), count)
                    .into_iter()
                    .map(|k| hotspots[k])
                    .collect();
                let picked: HashSet<Point> = chosen.iter().copied().collect();
                let rest: Vec<Point> = free.into_iter().filter(|p| !picked.contains(p)).collect();
                let more = (missing - count).min(rest.len());
                chosen.extend(
                    self.rng
                        .sample_indices(rest.len(), more)
                        .into_iter()
                        .map(|k| rest[k]),
                );
                for p in chosen {
                    let kind = geometry::food_kind(&mut self.rng);
                    self.food.insert(p, kind);
                    spawned.push(p);
                }
            }
            Layout::PyLarge {
                hotspots,
                cells_total,
            } => {
                let hotspots = hotspots.clone();
                let total = *cells_total;
                let size = self.size;
                let mut blocked = self.occupied();
                blocked.extend(self.obstacles.iter().copied());
                blocked.extend(self.food.keys().copied());
                for _ in 0..missing {
                    let use_hot = self.rng.random() < 0.72;
                    let draw = |rng: &mut PyRandom| {
                        if use_hot {
                            hotspots[rng.choice_index(hotspots.len())]
                        } else {
                            crate::geom::unlinear(rng.randbelow(total), size)
                        }
                    };
                    let mut p = draw(&mut self.rng);
                    while blocked.contains(&p) {
                        p = draw(&mut self.rng);
                    }
                    let kind = geometry::food_kind(&mut self.rng);
                    self.food.insert(p, kind);
                    blocked.insert(p);
                    spawned.push(p);
                }
            }
            Layout::Sparse {
                centers,
                hotspot,
                share,
            } => {
                let (centers, hotspot, share) = (centers.clone(), hotspot.clone(), *share);
                let occupied = self.occupied();
                for _ in 0..missing {
                    let use_hot = self.rng.random() < share;
                    let mut placed = None;
                    for _ in 0..10_000 {
                        let p = if use_hot {
                            let c = centers[self.rng.choice_index(centers.len())];
                            let o = hotspot[self.rng.choice_index(hotspot.len())];
                            [c[0] + o[0], c[1] + o[1], c[2] + o[2]]
                        } else {
                            geometry::random_cell(&mut self.rng, self.size)
                        };
                        if inside(p, self.size) && !self.is_blocked(&p, &occupied) {
                            placed = Some(p);
                            break;
                        }
                    }
                    let Some(p) = placed else { break };
                    let kind = geometry::food_kind(&mut self.rng);
                    self.food.insert(p, kind);
                    spawned.push(p);
                }
            }
        }
    }

    pub fn move_target(&self, from: Point, action: &str) -> Point {
        let action = match &self.motion {
            Some(m) => m.redirect(from, self.size, self.tick, action),
            None => action,
        };
        destination(
            from,
            direction(action).expect("validated action"),
            self.size,
            self.rules.horizontal_wrap,
        )
    }

    pub fn legal_moves(body: &VecDeque<Point>) -> Vec<&'static str> {
        if body.is_empty() {
            return vec![];
        }
        DIRECTIONS
            .iter()
            .filter(|(_, d)| body.len() == 1 || crate::geom::add(body[0], *d) != body[1])
            .map(|(n, _)| *n)
            .collect()
    }

    fn food_json(&self, p: &Point, kind: u8, rules: &RuleSet) -> Value {
        json!({"position": pjson(*p), "kind": kind, "value": rules.reward(kind)})
    }

    fn visible_points<'a>(
        &self,
        head: Point,
        candidates: impl Iterator<Item = &'a Point>,
        len: usize,
        contains: impl Fn(&Point) -> bool,
    ) -> Vec<Point> {
        let wrap = self.public_rules.horizontal_wrap;
        let mut out: Vec<Point> = if len <= self.view_ball.len() {
            candidates
                .filter(|p| distance(head, **p, self.size, wrap) <= self.radius)
                .copied()
                .collect()
        } else {
            let mut v = Vec::new();
            for o in &self.view_ball {
                let mut q = [head[0] + o[0], head[1] + o[1], head[2] + o[2]];
                if wrap {
                    q[0] = q[0].rem_euclid(self.size[0]);
                    q[1] = q[1].rem_euclid(self.size[1]);
                }
                if inside(q, self.size) && contains(&q) {
                    v.push(q);
                }
            }
            v
        };
        out.sort();
        out.dedup();
        out
    }

    pub fn snapshot_json(&self, with_static: bool) -> Value {
        let mut world = Map::new();
        world.insert("size".into(), pjson(self.size));
        world.insert("tick".into(), json!(self.tick));
        world.insert("turns".into(), json!(self.turns));
        world.insert("rule_revision".into(), json!(self.rule_revision));
        world.insert("rules".into(), self.rules.to_json());
        world.insert(
            "rule_change".into(),
            self.last_rule_change.clone().unwrap_or(Value::Null),
        );
        if with_static {
            let mut obstacles: Vec<&Point> = self.obstacles.iter().collect();
            obstacles.sort();
            world.insert(
                "obstacles".into(),
                Value::Array(obstacles.into_iter().map(|p| pjson(*p)).collect()),
            );
        } else {
            world.insert("obstacles_static".into(), json!(true));
        }
        world.insert(
            "food".into(),
            Value::Array(
                self.food
                    .iter()
                    .map(|(p, k)| self.food_json(p, *k, &self.rules))
                    .collect(),
            ),
        );
        let mut snakes = Map::new();
        for s in &self.snakes {
            snakes.insert(
                s.name.clone(),
                json!({
                    "body": s.body.iter().map(|p| pjson(*p)).collect::<Vec<_>>(),
                    "points": s.points,
                    "collisions": s.collisions,
                    "respawn_tick": s.respawn_tick,
                }),
            );
        }
        world.insert("snakes".into(), Value::Object(snakes));
        Value::Object(world)
    }

    pub fn observe_json(&self, bot: &str) -> Value {
        self.observation(bot, true)
    }

    /// Player-visible inputs for policies that only use geometry and food.
    pub fn observe_for_policy(&self, bot: &str) -> Value {
        self.observation(bot, false)
    }

    fn observation(&self, bot: &str, full: bool) -> Value {
        let me = self.snake(bot).expect("known participant");
        let head = me.body.front().copied();
        let wrap = self.public_rules.horizontal_wrap;
        let visible =
            |p: &Point| head.is_some_and(|h| distance(h, *p, self.size, wrap) <= self.radius);
        let obstacles: Vec<Value> = match head {
            Some(h) => self
                .visible_points(h, self.obstacles.iter(), self.obstacles.len(), |q| {
                    self.obstacles.contains(q)
                })
                .into_iter()
                .map(pjson)
                .collect(),
            None => vec![],
        };
        let food: Vec<Value> = match head {
            Some(h) => self
                .visible_points(h, self.food.keys(), self.food.len(), |q| {
                    self.food.contains_key(q)
                })
                .into_iter()
                .map(|p| self.food_json(&p, self.food[&p], &self.public_rules))
                .collect(),
            None => vec![],
        };
        let mut opponents = Map::new();
        for s in &self.snakes {
            if s.name == bot {
                continue;
            }
            let h = s
                .body
                .front()
                .filter(|p| visible(p))
                .map(|p| pjson(*p))
                .unwrap_or(Value::Null);
            let parts: Vec<Value> = s
                .body
                .iter()
                .filter(|p| visible(p))
                .map(|p| pjson(*p))
                .collect();
            if full || !h.is_null() || !parts.is_empty() {
                opponents.insert(s.name.clone(), json!({"head": h, "visible_body": parts}));
            }
        }
        let mut state = Map::new();
        state.insert("bot_id".into(), json!(bot));
        state.insert("size".into(), pjson(self.size));
        state.insert(
            "turns_remaining".into(),
            json!(self.turns as i64 - self.tick as i64),
        );
        state.insert(
            "body".into(),
            Value::Array(me.body.iter().map(|p| pjson(*p)).collect()),
        );
        state.insert("points".into(), json!(me.points));
        if full {
            let scores = self.snakes.iter().map(|s| (s.name.clone(), json!(s.points))).collect();
            state.insert("scores".into(), Value::Object(scores));
        }
        state.insert("collisions".into(), json!(me.collisions));
        state.insert("obstacles".into(), Value::Array(obstacles));
        state.insert("food".into(), Value::Array(food));
        state.insert("public_rules".into(), self.public_rules.to_json());
        state.insert(
            "public_rule_revision".into(),
            json!(self.public_rule_revision),
        );
        state.insert(
            "public_rule_change".into(),
            self.last_public_rule_change.clone().unwrap_or(Value::Null),
        );
        state.insert("opponents".into(), Value::Object(opponents));
        if let (Some(m), Some(h)) = (&self.motion, head) {
            if self.tick >= m.rollout_tick {
                let mut cells: Vec<Point> = ball_offsets(3)
                    .into_iter()
                    .map(|o| [h[0] + o[0], h[1] + o[1], h[2] + o[2]])
                    .filter(|p| inside(*p, self.size))
                    .collect();
                cells.sort();
                state.insert(
                    "tiles".into(),
                    Value::Array(
                        cells
                            .into_iter()
                            .map(|p| m.tile_json(p, self.size))
                            .collect(),
                    ),
                );
            }
        }
        Value::Object(state)
    }

    fn compute_fingerprint(&self) -> String {
        let mut h = Sha256::new();
        h.update(format!(
            "snake3d|{:?}|{}|{}|",
            self.size, self.seed, self.turns
        ));
        for s in &self.snakes {
            h.update(format!("seat:{}:{:?};", s.name, s.body.front()));
        }
        let mut obstacles: Vec<u64> = self
            .obstacles
            .iter()
            .map(|p| linear(*p, self.size))
            .collect();
        obstacles.sort_unstable();
        h.update(b"obstacles:");
        for o in obstacles {
            h.update(o.to_le_bytes());
        }
        h.update(b"food:");
        for (p, k) in &self.food {
            h.update(linear(*p, self.size).to_le_bytes());
            h.update([*k]);
        }
        h.update(self.rules.to_json().to_string());
        for c in self.scheduled.values() {
            h.update(serde_json::to_string(c).unwrap_or_default());
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Exact port of `Arena.advance`, plus the live server's target/cause report.
    pub fn advance(&mut self, actions: &IndexMap<String, String>) -> Result<TickResolution> {
        if self.tick >= self.turns
            || actions.len() != self.snakes.len()
            || !self.snakes.iter().all(|s| actions.contains_key(&s.name))
        {
            bail!("A running arena requires exactly one action per bot.");
        }
        self.activate_rules_inner();
        for s in &self.snakes {
            let action = actions[&s.name].as_str();
            if (s.body.is_empty() && action != "wait")
                || (!s.body.is_empty() && direction(action).is_none())
            {
                bail!("Invalid action for {}.", s.name);
            }
            if s.body.len() > 1
                && crate::geom::add(s.body[0], direction(action).unwrap()) == s.body[1]
            {
                bail!("A snake cannot reverse into its neck: {}.", s.name);
            }
        }
        let occupied = self.occupied();
        let mut targets: IndexMap<String, Point> = IndexMap::new();
        for s in &self.snakes {
            let action = actions[&s.name].as_str();
            if action != "wait" {
                targets.insert(s.name.clone(), self.move_target(s.body[0], action));
            }
        }
        let mut counts: HashMap<Point, u32> = HashMap::new();
        for t in targets.values() {
            *counts.entry(*t).or_default() += 1;
        }
        let mut causes = Map::new();
        for (name, t) in &targets {
            let mut reasons = Vec::new();
            if !inside(*t, self.size) {
                reasons.push("wall");
            }
            if self.obstacles.contains(t) {
                reasons.push("obstacle");
            }
            if occupied.contains(t) {
                reasons.push("body");
            }
            if counts[t] > 1 {
                reasons.push("same_target");
            }
            if !reasons.is_empty() {
                causes.insert(name.clone(), json!(reasons));
            }
        }
        let mut outcomes: IndexMap<String, Value> = IndexMap::new();
        let penalty = self.rules.collision_penalty;
        let delay = self.rules.respawn_delay as u32;
        for i in 0..self.snakes.len() {
            let name = self.snakes[i].name.clone();
            let previous = self.snakes[i].points;
            let mut collision = false;
            let mut reward = 0i64;
            if let Some(t) = targets.get(&name).copied() {
                if !inside(t, self.size)
                    || self.obstacles.contains(&t)
                    || occupied.contains(&t)
                    || counts[&t] > 1
                {
                    let s = &mut self.snakes[i];
                    s.body.clear();
                    s.points = (s.points - penalty).max(0);
                    s.collisions += 1;
                    s.respawn_tick = self.tick + delay + 1;
                    collision = true;
                } else {
                    let kind = self.food.remove(&t);
                    reward = kind.map(|k| self.rules.reward(k)).unwrap_or(0);
                    let s = &mut self.snakes[i];
                    s.body.push_front(t);
                    s.points += reward;
                    if kind.is_none() {
                        s.body.pop_back();
                    }
                }
            }
            let s = &self.snakes[i];
            outcomes.insert(
                name,
                json!({
                    "collision": collision,
                    "reward": reward,
                    "respawned": false,
                    "points_delta": s.points - previous,
                    "head": s.body.front().map(|p| pjson(*p)).unwrap_or(Value::Null),
                }),
            );
        }
        self.tick += 1;
        let mut arbiter = Vec::new();
        if self.tick < self.turns {
            for i in 0..self.snakes.len() {
                let s = &self.snakes[i];
                if s.body.is_empty()
                    && s.respawn_tick <= self.tick
                    && self.lives.is_none_or(|l| s.collisions < l)
                {
                    if let Some(p) = self.respawn_cell() {
                        let s = &mut self.snakes[i];
                        s.body = VecDeque::from([p]);
                        outcomes[&s.name]["respawned"] = json!(true);
                        arbiter.push(json!({"kind": "respawn", "tick": self.tick, "bot": s.name, "position": pjson(p)}));
                    }
                }
            }
            let mut spawned = Vec::new();
            self.replenish(&mut spawned);
            if !spawned.is_empty() {
                arbiter.push(json!({
                    "kind": "food", "tick": self.tick,
                    "positions": spawned.iter().map(|p| pjson(*p)).collect::<Vec<_>>(),
                }));
            }
        }
        let mut extra = IndexMap::new();
        extra.insert(
            "targets".to_string(),
            Value::Object(
                targets
                    .iter()
                    .map(|(n, p)| (n.clone(), pjson(*p)))
                    .collect(),
            ),
        );
        extra.insert("collision_causes".to_string(), Value::Object(causes));
        Ok(TickResolution {
            outcomes,
            extra,
            arbiter,
        })
    }

    /// Activate the change scheduled for the current tick (as `Arena.activate_rules`).
    pub fn activate_rules_public(&mut self) -> Option<Value> {
        self.activate_rules_inner()
    }

    fn activate_rules_inner(&mut self) -> Option<Value> {
        let change = self.scheduled.remove(&self.tick)?;
        let patch = canonical_patch(&change.changes);
        self.rules = self
            .rules
            .patched(&patch)
            .expect("validated when scheduled");
        self.rule_revision += 1;
        let record = json!({
            "revision": self.rule_revision,
            "effective_tick": change.effective_tick,
            "changes": patch,
            "visibility": change.visibility,
            "reason": change.reason,
        });
        self.last_rule_change = Some(record.clone());
        if change.visibility == "announced" {
            self.public_rules = self.public_rules.patched(&patch).expect("validated");
            self.public_rule_revision += 1;
            let mut public = record.clone();
            public["revision"] = json!(self.public_rule_revision);
            self.last_public_rule_change = Some(public);
        }
        Some(record)
    }
}

impl GameState for SnakeGame {
    fn mechanic(&self) -> &'static str {
        "snake3d"
    }
    fn match_id(&self) -> &str {
        &self.match_id
    }
    fn seed(&self) -> i128 {
        self.seed
    }
    fn tick(&self) -> u32 {
        self.tick
    }
    fn turns(&self) -> u32 {
        self.turns
    }
    fn map(&self) -> Value {
        pjson(self.size)
    }
    fn lives(&self) -> Option<u32> {
        self.lives
    }
    fn participants(&self) -> Vec<String> {
        self.snakes.iter().map(|s| s.name.clone()).collect()
    }
    fn activate_rules(&mut self) -> Option<Value> {
        self.activate_rules_inner()
    }
    fn mark_observed(&mut self) {
        self.observed_tick = self.tick as i64;
    }
    fn schedule(&mut self, change: RuleChange) -> Result<()> {
        let tick = change.effective_tick;
        let patch = canonical_patch(&change.changes);
        if patch.is_empty() {
            bail!("Provide at least one rule change.");
        }
        if patch.len() != change.changes.iter().filter(|(_, v)| !v.is_null()).count() {
            bail!(
                "Unknown rule in change: {:?}",
                change.changes.keys().collect::<Vec<_>>()
            );
        }
        self.rules.patched(&patch)?;
        let first = (self.tick as i64).max(self.observed_tick + 1);
        if !(first <= tick as i64 && tick < self.turns) {
            bail!("The rule change must target a tick whose observation has not been opened.");
        }
        if self.scheduled.contains_key(&tick)
            || self
                .last_rule_change
                .as_ref()
                .is_some_and(|c| c["effective_tick"] == json!(tick))
        {
            bail!("A rule change is already scheduled or applied for tick {tick}.");
        }
        if !matches!(change.visibility.as_str(), "hidden" | "announced") {
            bail!("visibility must be hidden or announced");
        }
        self.scheduled.insert(tick, change);
        Ok(())
    }
    fn scheduled(&self) -> Vec<RuleChange> {
        self.scheduled.values().cloned().collect()
    }
    fn rule_scenario(&self) -> Value {
        self.scenario.clone()
    }
    fn rules_shuffled(&self) -> bool {
        self.shuffled
    }
    fn snapshot(&self, with_static: bool) -> Value {
        self.snapshot_json(with_static)
    }
    fn static_layers(&self) -> Value {
        let mut obstacles: Vec<&Point> = self.obstacles.iter().collect();
        obstacles.sort();
        json!({"obstacles": obstacles.into_iter().map(|p| pjson(*p)).collect::<Vec<_>>()})
    }
    fn observe(&self, participant: &str) -> Value {
        self.observe_json(participant)
    }
    fn needs_command(&self, participant: &str) -> bool {
        self.snake(participant).is_some_and(|s| !s.body.is_empty())
    }
    fn eliminated(&self, participant: &str) -> bool {
        match (self.lives, self.snake(participant)) {
            (Some(l), Some(s)) => s.collisions >= l,
            _ => false,
        }
    }
    fn validate_command(&self, participant: &str, action: &Value) -> Result<(), &'static str> {
        let s = self.snake(participant).ok_or("unknown")?;
        match action.as_str() {
            Some(a) if SnakeGame::legal_moves(&s.body).contains(&a) => Ok(()),
            _ => Err("illegal"),
        }
    }
    fn fallback_command(&self, participant: &str, previous: Option<&Value>) -> Value {
        let s = self.snake(participant).expect("known");
        let options = SnakeGame::legal_moves(&s.body);
        match previous.and_then(Value::as_str) {
            Some(p) if options.contains(&p) => json!(p),
            _ => json!(options[0]),
        }
    }
    fn idle_command(&self, _participant: &str) -> Value {
        json!("wait")
    }
    fn remembers(&self, action: &Value) -> bool {
        action.as_str() != Some("wait")
    }
    fn resolve(&mut self, actions: &IndexMap<String, Value>) -> Result<TickResolution> {
        let plain: IndexMap<String, String> = actions
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
            .collect();
        self.advance(&plain)
    }
    fn fingerprint(&self) -> String {
        self.fingerprint.clone()
    }
    fn progress(&self) -> Value {
        json!({
            "tick": self.tick,
            "turns": self.turns,
            "alive_now": self.snakes.iter().filter(|s| !s.body.is_empty()).count(),
            "eliminated": self.snakes.iter().filter(|s| self.lives.is_some_and(|l| s.collisions >= l)).count(),
            "rule_revision": self.rule_revision,
        })
    }
    fn summarize(&self, journal: &Path) -> Result<Value> {
        report::summarize(journal)
    }
    fn scores(&self) -> IndexMap<String, i64> {
        self.snakes
            .iter()
            .map(|s| (s.name.clone(), s.points))
            .collect()
    }
}

#[cfg(test)]
mod tests;
