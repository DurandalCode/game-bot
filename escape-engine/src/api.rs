//! Wire types of the real API (openapi.yml of games.datsteam.dev/static/ratrace).
//! Every field is optional on input: empty lists may be missing in the JSON.
//! Shapes confirmed against games-test.datsteam.dev on 2026-12-11 are marked
//! CONFIRMED; the rest still follows the OpenAPI text.
use serde::{Deserialize, Serialize};

pub type P2 = [i32; 2];

/// A pile of coins or cheese on the floor.
///
/// CONFIRMED: the test server sends cheese as `[[x, y], ...]` (a cell, no
/// amount). The OpenAPI text and older journals use `[x, y, n]`. Coins were
/// never observed yet, so every form is accepted for both: `[x, y]`,
/// `[x, y, n]`, `{"position": [x, y], "amount" | "count": n}`.
/// `amount: None` means the server did not say how many pieces lie there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pile {
    pub position: P2,
    pub amount: Option<u32>,
}

impl Pile {
    pub fn at(x: i32, y: i32) -> Pile {
        Pile { position: [x, y], amount: None }
    }
    /// ASSUMPTION: a pile without an amount holds one piece.
    pub fn amount_or_one(&self) -> u32 {
        self.amount.unwrap_or(1)
    }
}

impl Serialize for Pile {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.amount {
            None => self.position.serialize(s),
            Some(n) => [self.position[0], self.position[1], n as i32].serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Pile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Pile, D::Error> {
        use serde::de::Error;
        let v = serde_json::Value::deserialize(d)?;
        let int = |v: &serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
        match &v {
            serde_json::Value::Array(a) if a.len() == 2 || a.len() == 3 => {
                let (Some(x), Some(y)) = (int(&a[0]), int(&a[1])) else {
                    return Err(D::Error::custom(format!("pile: bad coordinates {v}")));
                };
                let amount = match a.get(2) {
                    None => None,
                    Some(n) => Some(n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| D::Error::custom(format!("pile: bad amount {v}")))?),
                };
                Ok(Pile { position: [x, y], amount })
            }
            serde_json::Value::Object(o) => {
                let pos = o.get("position").and_then(|p| p.as_array()).filter(|p| p.len() == 2);
                let (Some(x), Some(y)) = (pos.and_then(|p| int(&p[0])), pos.and_then(|p| int(&p[1]))) else {
                    return Err(D::Error::custom(format!("pile: no position in {v}")));
                };
                let amount = ["amount", "count", "coins", "cheese"].iter().find_map(|k| o.get(*k)).and_then(|n| n.as_u64()).map(|n| n as u32);
                Ok(Pile { position: [x, y], amount })
            }
            _ => Err(D::Error::custom(format!("pile: expected [x, y], [x, y, n] or an object, got {v}"))),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pocket {
    pub coins: u32,
    pub cheese: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EquipDto {
    pub armor: u32,
    pub belt: u32,
    pub boots: u32,
    pub cap: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MouseDto {
    pub id: String,
    pub position: P2,
    pub facing: String,
    pub hp: i32,
    pub speed: u32,
    pub pocket: Pocket,
    pub equipment: EquipDto,
    pub dash_cooldown: u32,
    pub immunity_turns: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_by: Option<Vec<String>>,
    /// CONFIRMED (enemies only, not in the OpenAPI text): the cells the mouse
    /// walked on the last turn, its start cell first, at most the last 4.
    /// Absent when it did not move.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub walked: Option<Vec<P2>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BagDto {
    pub position: P2,
    pub coins: u32,
    pub cheese: u32,
    pub armor: u32,
    pub belt: u32,
    pub boots: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BallDto {
    #[serde(rename = "type")]
    pub kind: String,
    pub position: P2,
    pub facing: String,
    pub active: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TrapEventDto {
    pub mouse_id: String,
    pub position: P2,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MoveResult {
    pub mouse_id: String,
    pub action: String,
    pub alive: bool,
    pub completed: bool,
    pub facing: String,
    pub position: P2,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub requested: u32,
    pub steps: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Arena {
    pub round_id: String,
    pub turn_no: u32,
    pub next_turn_in: f64,
    pub mice: Vec<MouseDto>,
    pub enemy: Vec<MouseDto>,
    pub cells: Vec<P2>,
    pub walls: Vec<P2>,
    /// never seen on the test server yet; every pile form is accepted
    pub coins: Vec<Pile>,
    /// CONFIRMED: `[[x, y], ...]` without an amount
    pub cheese: Vec<Pile>,
    pub bags: Vec<BagDto>,
    pub boots: Vec<P2>,
    pub belts: Vec<P2>,
    pub armors: Vec<P2>,
    pub caps: Vec<P2>,
    /// CONFIRMED: `{"position", "type": "ball", "facing", "active"}`
    pub traps: Vec<BallDto>,
    /// CONFIRMED: `{"mouseId", "position", "type"}`; seen only for balls
    /// (teleports leave no event, see README)
    pub trap_events: Vec<TrapEventDto>,
    /// CONFIRMED: `{"mouseId", "action": "move" | "turn", "requested", "steps",
    /// "completed", "alive", "position", "facing", "reason"?}`
    pub moves: Vec<MoveResult>,
}

/// Top-level keys of `GET /api/arena` seen on the test server (2026-12-11).
pub const CONFIRMED_ARENA_KEYS: [&str; 11] =
    ["roundId", "turnNo", "nextTurnIn", "mice", "walls", "cells", "moves", "enemy", "cheese", "traps", "trapEvents"];

impl Arena {
    /// Parse one `/api/arena` body. Unlike a plain `serde_json::from_str`,
    /// the error names the field that did not fit, so a journal reader can
    /// report it instead of dropping the frame silently.
    pub fn parse(v: &serde_json::Value) -> Result<Arena, String> {
        serde_json::from_value::<Arena>(v.clone()).map_err(|e| {
            let field = v.as_object().and_then(|o| {
                o.iter().find(|(k, x)| {
                    let mut one = serde_json::Map::new();
                    one.insert((*k).clone(), (*x).clone());
                    serde_json::from_value::<Arena>(serde_json::Value::Object(one)).is_err()
                })
            });
            match field {
                Some((k, _)) => format!("field {k}: {e}"),
                None => e.to_string(),
            }
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MouseCmd {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<P2>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub boost: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub equip: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Command {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_no: Option<u32>,
    pub mice: Vec<MouseCmd>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recall: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub change_respawn: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PublicError {
    pub code: i32,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LogMessage {
    pub time: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_doc_examples() {
        let a: Arena = serde_json::from_str(
            r#"{"roundId":"7-3f9a1c","turnNo":125,"nextTurnIn":0.6,"mice":[{"id":"mouse-1","position":[10,7],"speed":5}]}"#,
        )
        .unwrap();
        assert_eq!(a.mice[0].position, [10, 7]);
        assert!(a.enemy.is_empty());
        let c: Command = serde_json::from_str(
            r#"{"roundId":"7-3f9a1c","turnNo":125,"mice":[{"id":"mouse-1","path":[[11,7],[12,7],[12,8]]},
               {"heal":1,"id":"mouse-2"},{"boost":true,"id":"m4","path":[[20,7],[21,7]],"target":"x"},
               {"equip":["cap"],"id":"m5"}]}"#,
        )
        .unwrap();
        assert_eq!(c.mice.len(), 4);
        let m: MoveResult = serde_json::from_str(
            r#"{"mouseId":"mouse-1","requested":3,"steps":2,"completed":false,"reason":"wall","position":[12,7]}"#,
        )
        .unwrap();
        assert_eq!(m.reason, "wall");
    }
}
