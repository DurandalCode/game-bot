//! Core types.
use serde::{Deserialize, Serialize};

pub type Pos = (i32, i32);

/// ASSUMPTION: "up" is -Y (screen convention). The rules only pin +X = right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    pub const ALL: [Dir; 4] = [Dir::Up, Dir::Right, Dir::Down, Dir::Left];
    pub fn delta(self) -> (i32, i32) {
        match self {
            Dir::Up => (0, -1),
            Dir::Down => (0, 1),
            Dir::Left => (-1, 0),
            Dir::Right => (1, 0),
        }
    }
    pub fn step(self, p: Pos) -> Pos {
        let (dx, dy) = self.delta();
        (p.0 + dx, p.1 + dy)
    }
    pub fn opposite(self) -> Dir {
        match self {
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
        }
    }
    pub fn from_step(a: Pos, b: Pos) -> Option<Dir> {
        match (b.0 - a.0, b.1 - a.1) {
            (0, -1) => Some(Dir::Up),
            (0, 1) => Some(Dir::Down),
            (-1, 0) => Some(Dir::Left),
            (1, 0) => Some(Dir::Right),
            _ => None,
        }
    }
    pub fn parse(s: &str) -> Option<Dir> {
        match s {
            "up" => Some(Dir::Up),
            "down" => Some(Dir::Down),
            "left" => Some(Dir::Left),
            "right" => Some(Dir::Right),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Dir::Up => "up",
            Dir::Down => "down",
            Dir::Left => "left",
            Dir::Right => "right",
        }
    }
    pub fn is_horizontal(self) -> bool {
        matches!(self, Dir::Left | Dir::Right)
    }
}

pub fn manhattan(a: Pos, b: Pos) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Outside,
    Wall,
    Floor,
    /// start zone with its index
    Spawn(u16),
    /// evacuation teleport in the centre
    Exit,
    /// shadow only: never observed; not walkable, so no route claims to cross it
    Unknown,
}

impl Tile {
    pub fn walkable(self) -> bool {
        matches!(self, Tile::Floor | Tile::Spawn(_) | Tile::Exit)
    }
    pub fn is_spawn(self) -> bool {
        matches!(self, Tile::Spawn(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Item {
    Boots,
    Belt,
    Armor,
    Cap,
}

impl Item {
    pub const ALL: [Item; 4] = [Item::Boots, Item::Belt, Item::Armor, Item::Cap];
    pub fn parse(s: &str) -> Option<Item> {
        match s {
            "boots" => Some(Item::Boots),
            "belt" => Some(Item::Belt),
            "armor" => Some(Item::Armor),
            "cap" => Some(Item::Cap),
            _ => None,
        }
    }
    pub fn idx(self) -> usize {
        match self {
            Item::Boots => 0,
            Item::Belt => 1,
            Item::Armor => 2,
            Item::Cap => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Equipment {
    pub boots: bool,
    pub belt: bool,
    pub armor: bool,
    pub cap: bool,
}

impl Equipment {
    pub fn has(&self, it: Item) -> bool {
        match it {
            Item::Boots => self.boots,
            Item::Belt => self.belt,
            Item::Armor => self.armor,
            Item::Cap => self.cap,
        }
    }
    pub fn set(&mut self, it: Item, v: bool) {
        match it {
            Item::Boots => self.boots = v,
            Item::Belt => self.belt = v,
            Item::Armor => self.armor = v,
            Item::Cap => self.cap = v,
        }
    }
}

/// Why a mouse is no longer on the map (`Mouse::alive` only says whether it
/// is). Kept in `World::fates`, not in `Mouse`, so code that builds `Mouse`
/// literals keeps compiling. Local engine data, not a field of the live API.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fate {
    #[default]
    OnMap,
    Evacuated,
    Dead,
    Recalled,
}

/// Local outcome of a mouse that left the map on the last turn. Reported only
/// after the fact and only for own mice, so it reveals no exit in advance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseOutcome {
    pub mouse_id: String,
    /// "evacuated" | "dead" | "recalled"
    pub fate: Fate,
}

#[derive(Clone, Debug)]
pub struct Mouse {
    pub id: String,
    pub team: usize,
    pub pos: Pos,
    pub facing: Dir,
    pub hp: i32,
    pub coins: u32,
    pub cheese: u32,
    pub eq: Equipment,
    /// first turn a dash is allowed again
    pub dash_ready_at: u32,
    /// remaining turns of post-spawn immunity (counts only after leaving spawn)
    pub immunity: u32,
    pub left_spawn: bool,
    pub spawned_at: u32,
    pub alive: bool,
    /// last 4 cells actually walked (truncations included, dash target excluded);
    /// local data: the live wire format of this field is not confirmed
    pub trail: Vec<Pos>,
    pub distance: u64,
    /// distance walked on the outer ring during the current run (achievement)
    pub ring_run: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapKind {
    Hatch,
    Teleport,
}

#[derive(Clone, Debug)]
pub struct StaticTrap {
    pub kind: TrapKind,
    pub pos: Pos,
    /// active from this turn on
    pub active_from: u32,
}

#[derive(Clone, Debug)]
pub struct Ball {
    pub pos: Pos,
    pub dir: Dir,
    pub active_from: u32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Bag {
    pub coins: u32,
    pub cheese: u32,
    pub items: [u32; 4],
}

impl Bag {
    pub fn is_empty(&self) -> bool {
        self.coins == 0 && self.cheese == 0 && self.items.iter().all(|&n| n == 0)
    }
}

/// Small deterministic RNG (splitmix64).
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}
