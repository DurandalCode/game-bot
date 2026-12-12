//! Wire types of the real API (openapi.yml of games.datsteam.dev/static/ratrace).
//! Every field is optional on input: empty lists may be missing in the JSON.
use serde::{Deserialize, Serialize};

pub type P2 = [i32; 2];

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
    pub coins: Vec<[i32; 3]>,
    pub cheese: Vec<[i32; 3]>,
    pub bags: Vec<BagDto>,
    pub boots: Vec<P2>,
    pub belts: Vec<P2>,
    pub armors: Vec<P2>,
    pub caps: Vec<P2>,
    pub traps: Vec<BallDto>,
    pub trap_events: Vec<TrapEventDto>,
    pub moves: Vec<MoveResult>,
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
