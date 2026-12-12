//! Pure strategy analysis over the team's partial knowledge. No server I/O.
pub type Pos = (i32, i32);
#[derive(Default, Clone, Debug)]
pub struct Mouse {
    pub id: String,
    pub pos: Pos,
    pub hp: i32,
    pub coins: i32,
    pub cheese: i32,
    pub boots: bool,
    pub belt: bool,
    pub armor: bool,
    pub cap: bool,
}
impl Mouse {
    pub fn speed(&self) -> i32 {
        if self.boots {
            7
        } else {
            5
        }
    }
    pub fn capacity(&self) -> i32 {
        if self.belt {
            7
        } else {
            5
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Coins,
    Cheese,
    Boots,
    Belt,
    Armor,
    Cap,
    Bag,
    Enemy,
    Frontier,
    Exit,
}
#[derive(Clone, Debug)]
pub struct OptionPath {
    pub mouse: usize,
    pub target: Pos,
    pub kind: Kind,
    pub amount: i32,
    /// Estimated turns to target and from target to exit. Unknown exit costs are estimates.
    pub turns: i32,
    pub onward: i32,
    /// Estimated probability of loss on route in [0,1], age in turns.
    pub risk: f64,
    pub age: i32,
}
#[derive(Default, Clone, Debug)]
pub struct State {
    pub turn: i32,
    pub remaining: i32,
    pub score: i32,
    pub mice: Vec<Mouse>,
    pub options: Vec<OptionPath>,
}
/// Each choice indexes State.options. Higher utility is better.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub choices: Vec<usize>,
    pub utility: f64,
}
pub fn distance(a: Pos, b: Pos) -> i32 {
    a.0.abs_diff(b.0)
        .saturating_add(a.1.abs_diff(b.1))
        .min(i32::MAX as u32) as i32
}

pub mod convoy;
pub mod fan_in;
pub mod hybrid;
#[cfg(feature = "layer")]
pub mod layer;
pub mod pairs;
pub mod pirates;
pub mod scavengers;
pub mod speedrun;
pub mod swarm;
pub type Analyzer = fn(&State) -> Plan;
pub const ANALYZERS: &[(&str, Analyzer)] = &[
    ("swarm", swarm::analyze),
    ("pairs", pairs::analyze),
    ("fan_in", fan_in::analyze),
    ("convoy", convoy::analyze),
    ("speedrun", speedrun::analyze),
    ("pirates", pirates::analyze),
    ("scavengers", scavengers::analyze),
    ("hybrid", hybrid::analyze),
];
