//! Core data types shared by the engine, the rules and the journals.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Board coordinate `[x, y]`, the same order as in the journals and the DatsSol API.
pub type Pos = (i32, i32);

pub const N4: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Clay,
    Chalk,
}

/// One buildable cell. `a` and `b` are the two integer attributes stored per cell in the
/// `start.terrain` journal rows (`[x, y, kind, a, b]`). Their meaning is inferred, see RULES.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub kind: Kind,
    pub a: i32,
    pub b: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Link,
    Service,
    Disrupt,
    Hold,
}

/// A plan as it appears in `http_accept.plan`: `{"action": "link", "at": [x, y]}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub action: ActionKind,
    #[serde(with = "opt_pos")]
    pub at: Option<Pos>,
}

impl Plan {
    pub fn hold() -> Self {
        Plan { action: ActionKind::Hold, at: None }
    }
    pub fn new(action: ActionKind, at: Pos) -> Self {
        Plan { action, at: Some(at) }
    }
}

pub mod opt_pos {
    use super::Pos;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &Option<Pos>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some((x, y)) => s.collect_seq([*x, *y]),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Pos>, D::Error> {
        let v: Option<Vec<i32>> = Option::deserialize(d)?;
        Ok(v.and_then(|v| if v.len() == 2 { Some((v[0], v[1])) } else { None }))
    }
}

/// Rule values that the hidden schedule may change during a match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuleValues {
    pub clay_yield: i64,
    pub chalk_yield: i64,
    pub link_cost: i64,
    #[serde(default = "one")]
    pub contract: i64,
}
fn one() -> i64 {
    1
}

impl Default for RuleValues {
    fn default() -> Self {
        RuleValues { clay_yield: 5, chalk_yield: 2, link_cost: 4, contract: 1 }
    }
}

impl RuleValues {
    pub fn apply(&mut self, changes: &BTreeMap<String, i64>) {
        for (k, v) in changes {
            match k.as_str() {
                "clay_yield" => self.clay_yield = *v,
                "chalk_yield" => self.chalk_yield = *v,
                "link_cost" => self.link_cost = *v,
                "contract" => self.contract = *v,
                _ => {}
            }
        }
    }
    pub fn yield_of(&self, k: Kind) -> i64 {
        match k {
            Kind::Clay => self.clay_yield,
            Kind::Chalk => self.chalk_yield,
        }
    }
}

/// A relay on the board (arbiter state; players see only part of it).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Relay {
    pub owner: usize,
    pub hp: i64,
    pub built: i64,
    pub last_service: i64,
    pub home: bool,
}
