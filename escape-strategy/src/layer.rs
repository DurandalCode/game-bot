//! Observation-only planning. Pass exactly one complete, authoritative endpoint
//! snapshot per turn. Intermediate movement evidence can confirm terrain only.
//! No server or simulator objects enter this API. An adapter normalizes frames.
//! Coordinates use +x right and +y down. Mouse speed follows the shared boots
//! rule. `visible` contains one complete contents snapshot per actually seen
//! cell. Omission outside this mask carries no negative evidence.
//!
//! ```
//! use escape_strategy::{layer::{Observation, WorldModel}, swarm};
//! let mut world = WorldModel::default(); // keep across calls and expeditions
//! let frame = Observation { round_id: "r1".into(), turn: 1, remaining: 900,
//!                           ..Default::default() };
//! let decision = world.step(frame, swarm::analyze).unwrap();
//! assert!(decision.orders.is_empty()); // no living mice in this snapshot
//! ```
//!
//! OptionPath.amount is the observed pile size (equipment = 1), 0 for an
//! unopened bag, visible carried coins for Enemy, 1 evacuation for Exit, and
//! estimated new cells in the scout's endpoint view (discounted for overlap)
//! for Frontier. Risk is a bounded, uncalibrated estimate of mouse loss on the
//! outward trip, including hazards, stale geometry and visible combat exposure.
//! It is not the chance of finding the loot. Dynamic evidence has separate age
//! and confidence. Enemy travel ends at an attack/approach position.
//!
//! OptionDetail disambiguates return-trip estimates in the scalar State API.
//! Confirmed routes use known geometry, subject to future occupancy and traps.
//! Each accepted frame replaces all route trees, even if geometry is unchanged.
//! The caller can cache the returned Decision for retries of its own I/O.
//!
//! The search keeps one fastest observed route per cell, breaking ties on
//! exposure. Active teleports, fatal known hatch sequences and return through
//! an evacuation endpoint are conservatively excluded. It can miss safer,
//! slower routes. ETA assumes normal progress with current gear. Later pickups,
//! opponents and server truncation can change the next turn. Unseen traps and
//! walls are never inferred from shape. Enemy approach ETA is time to stage
//! and face the last visible target. No future attack is guaranteed.
//!
//! For integration, expose `Onward` and `Engagement` to an analyzer needing
//! uncertainty/feasibility alongside the scalar options. Today they are kept
//! in `Decision.details`, aligned by option index. For a known exit with no
//! observed return path, the scalar onward is remaining + 1.
use crate::{Mouse, Plan, Pos, State};
use std::collections::{BTreeMap, BTreeSet};

mod memory;
mod orders;
mod routing;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dir {
    Up,
    Right,
    Down,
    Left,
}
impl Dir {
    const ALL: [Dir; 4] = [Self::Up, Self::Right, Self::Down, Self::Left];
    fn delta(self) -> Pos {
        match self {
            Self::Up => (0, -1),
            Self::Right => (1, 0),
            Self::Down => (0, 1),
            Self::Left => (-1, 0),
        }
    }
    fn opposite(self) -> Self {
        Self::ALL[(self as usize + 2) % 4]
    }
    fn step(self, p: Pos) -> Option<Pos> {
        let (x, y) = self.delta();
        Some((p.0.checked_add(x)?, p.1.checked_add(y)?))
    }
    fn between(a: Pos, b: Pos) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.step(a) == Some(b))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terrain {
    Unknown,
    Wall,
    Floor,
    Spawn,
    Exit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Vision,
    OwnPosition,
    Movement,
    TrapEvent,
    SpawnReport,
    Outcome,
}
#[derive(Clone, Debug)]
pub struct Fact<T> {
    pub value: T,
    pub turn: i32,
    pub source: Source,
}
impl<T> Fact<T> {
    pub fn age(&self, now: i32) -> i32 {
        now.saturating_sub(self.turn).max(0)
    }
    /// Recency weight, not a calibrated probability. Call with the current turn.
    pub fn confidence(&self, now: i32) -> f64 {
        1.0 / (1.0 + self.age(now) as f64 / 4.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Resource {
    Coins,
    Cheese,
    Boots,
    Belt,
    Armor,
    Cap,
}
/// `Floor` explicitly confirms ordinary floor. Use `Visible::passage` for
/// unlabelled passable cells. The latter preserves earlier spawn/exit tags.
#[derive(Clone, Debug)]
pub struct Visible {
    pub pos: Pos,
    pub terrain: Terrain,
    pub unlabelled: bool,
    pub loot: Vec<(Resource, i32)>,
    pub bag: bool,
}
impl Visible {
    pub fn cell(pos: Pos, terrain: Terrain) -> Self {
        Self {
            pos,
            terrain,
            unlabelled: false,
            loot: vec![],
            bag: false,
        }
    }
    pub fn passage(pos: Pos) -> Self {
        Self {
            unlabelled: true,
            ..Self::cell(pos, Terrain::Floor)
        }
    }
}
#[derive(Clone, Debug)]
pub struct Ally {
    pub mouse: Mouse,
    pub facing: Dir,
    /// None when cooldown not supplied.
    pub dash_ready: Option<bool>,
}
#[derive(Clone, Debug)]
pub struct Enemy {
    pub id: String,
    pub pos: Pos,
    pub facing: Dir,
    pub hp: i32,
    pub coins: i32,
    pub seen_by: Vec<String>,
    pub immune: Option<bool>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stationary {
    Hatch,
    Teleport,
}
#[derive(Clone, Copy, Debug)]
pub struct Trigger {
    pub pos: Pos,
    pub trap: Stationary,
    /// Actual trigger turn N, usually snapshot turn minus one.
    pub turn: i32,
}
#[derive(Clone, Debug)]
pub struct Ball {
    pub id: String,
    pub pos: Pos,
    pub direction: Option<Dir>,
}
/// Only evidence from a resolved move tied to its round and actual turn.
/// Ambiguous truncation, collisions, and unexecuted suffixes supply no evidence.
#[derive(Clone, Debug)]
pub struct MoveEvidence {
    pub turn: i32,
    pub crossed: Vec<Pos>,
    pub confirmed_wall: Option<Pos>,
}
/// Authoritative terrain-only evidence such as the endpoint of a confirmed
/// evacuation or a server-confirmed blocked spawn entrance. No visibility,
/// loot or neighboring cells are inferred from it.
#[derive(Clone, Copy, Debug)]
pub enum Landmark {
    Spawn,
    Exit,
}
#[derive(Clone, Copy, Debug)]
pub struct LandmarkReport {
    pub turn: i32,
    pub pos: Pos,
    pub landmark: Landmark,
}
#[derive(Default, Clone, Debug)]
pub struct Observation {
    /// Round IDs are opaque and unique. First occurrence must be delivered in
    /// authoritative round order. Frames for previously retired IDs are ignored.
    pub round_id: String,
    pub trip_id: String,
    pub turn: i32,
    /// Number of playable turns including this one.
    pub remaining: i32,
    pub score: i32,
    pub mice: Vec<Ally>,
    pub visible: Vec<Visible>,
    pub enemies: Vec<Enemy>,
    pub balls: Vec<Ball>,
    pub triggers: Vec<Trigger>,
    pub moves: Vec<MoveEvidence>,
    pub landmarks: Vec<LandmarkReport>,
    /// Optional confirmed spawn anchor for THIS expedition (one per trip).
    pub spawn_anchor: Option<Pos>,
}
#[derive(Default, Debug)]
pub struct WorldModel {
    round: Option<String>,
    retired: BTreeSet<String>,
    trip: String,
    now: i32,
    remaining: i32,
    score: i32,
    tiles: BTreeMap<Pos, Fact<Terrain>>,
    // Explicit type evidence has its own clock. Traversal does not refresh
    // confirmation of a spawn or exit label.
    labels: BTreeMap<Pos, Fact<Terrain>>,
    loot: BTreeMap<Pos, Fact<Vec<(Resource, i32)>>>,
    bags: BTreeMap<Pos, Fact<()>>,
    enemies: BTreeMap<String, Fact<Enemy>>,
    balls: BTreeMap<String, Fact<Ball>>,
    traps: BTreeMap<Pos, Fact<Stationary>>,
    anchors: BTreeMap<String, Pos>,
    mice: Vec<Ally>,
    poses: BTreeMap<(Pos, Dir), i32>,
    exit: Option<Pos>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ignored {
    Duplicate,
    Late,
    RetiredRound,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Onward {
    Known,
    /// Observed return geometry crosses or starts on a stationary trap.
    TrapEstimate,
    CenterEstimate,
    ExplorationEstimate,
    NoKnownRoute,
}
#[derive(Clone, Debug)]
pub enum Engagement {
    Approach,
    Dash { boost: bool },
}
#[derive(Clone, Debug)]
pub struct OptionDetail {
    /// Personal dash eligibility before coordinating squad endpoints.
    pub engagement: Option<Engagement>,
    pub onward: Onward,
    pub confidence: f64,
    pub arrival: Pos,
    pub facing: Option<Dir>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    Turn(Dir),
    Move(Vec<Pos>),
    /// Path includes the final attack marker. Never use it as the predicted endpoint.
    Dash {
        target: String,
        path: Vec<Pos>,
        boost: bool,
    },
}
#[derive(Clone, Debug)]
pub struct Order {
    pub mouse_id: String,
    pub choice: Option<usize>,
    pub action: Action,
    pub expected_endpoint: Pos,
}
#[derive(Debug)]
pub struct Decision {
    pub round_id: String,
    pub turn: i32,
    pub state: State,
    pub details: Vec<OptionDetail>,
    pub plan: Plan,
    pub orders: Vec<Order>,
}

impl WorldModel {
    /// Analyze once per accepted snapshot. Rejected frames never produce orders.
    pub fn step(
        &mut self,
        obs: Observation,
        analyze: impl FnOnce(&State) -> Plan,
    ) -> Result<Decision, Ignored> {
        self.observe(obs)?;
        let (state, details, drafts) = self.options();
        let plan = analyze(&state);
        let orders = self.coordinate(&state, &plan, &drafts);
        Ok(Decision {
            round_id: self.round.clone().unwrap(),
            turn: self.now,
            state,
            details,
            plan,
            orders,
        })
    }
}
