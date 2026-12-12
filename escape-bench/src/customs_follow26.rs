//! A projection solely for scoring ordinary moves after this turn's dash
//! assignments. The real enemy list still owns occupancy and dash legality.
use crate::{
    api::{Arena, MouseDto},
    engine::TeamCmd,
    model::Dir,
    params::Params,
};

/// Call only for a non-immune enemy with a known facing, as in Watch::assign.
pub(crate) fn projected(a: &Arena, c: &TeamCmd, e: &MouseDto, facing: Dir) -> (i32, bool) {
    let rules = Params::default();
    let mut hp = e.hp;
    let mut shield = e.equipment.armor > 0;
    for order in c.mice.iter().filter(|o| o.target.as_ref() == Some(&e.id)) {
        if shield {
            shield = false;
            continue;
        }
        let Some(dir) = a
            .mice
            .iter()
            .find(|m| m.id == order.id)
            .and_then(|m| Dir::parse(&m.facing))
        else {
            continue;
        };
        hp -= if dir == facing {
            rules.dmg_back
        } else if dir == facing.opposite() {
            rules.dmg_front
        } else {
            rules.dmg_side
        };
    }
    (hp, shield)
}

pub(crate) fn forecast(a: &Arena, c: &TeamCmd) -> Vec<MouseDto> {
    let mut enemies = a.enemy.clone();
    for e in &mut enemies {
        if e.immunity_turns > 0 {
            continue;
        }
        let Some(facing) = Dir::parse(&e.facing) else {
            continue;
        };
        let (hp, shield) = projected(a, c, e, facing);
        e.hp = hp;
        if !shield {
            e.equipment.armor = 0;
        }
    }
    enemies.retain(|e| e.hp > 0);
    enemies
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MouseCmd;

    fn mouse(id: &str, face: &str, hp: i32) -> MouseDto {
        MouseDto {
            id: id.into(),
            facing: face.into(),
            hp,
            ..Default::default()
        }
    }

    fn attack(id: &str, target: &str) -> MouseCmd {
        MouseCmd {
            id: id.into(),
            target: Some(target.into()),
            ..Default::default()
        }
    }

    #[test]
    fn drops_projected_finishes_in_place_and_leaves_observation_intact() {
        let a = Arena {
            mice: vec![
                mouse("a", "right", 100),
                mouse("b", "down", 100),
                mouse("c", "up", 100),
            ],
            enemy: vec![
                mouse("one", "right", 100),
                mouse("two", "right", 30),
                mouse("three", "down", 50),
            ],
            ..Default::default()
        };
        let c = TeamCmd {
            mice: vec![attack("a", "one"), attack("b", "two"), attack("c", "three")],
            ..Default::default()
        };
        let projected = forecast(&a, &c);
        assert_eq!(
            projected,
            vec![mouse("one", "right", 50), mouse("three", "down", 30)]
        );
        assert_eq!(a.enemy.len(), 3);
        assert_eq!(a.enemy[0].hp, 100);
    }

    #[test]
    fn first_planned_hit_consumes_armor_and_immunity_prevents_damage() {
        let mut a = Arena {
            mice: vec![
                mouse("a", "right", 100),
                mouse("b", "down", 100),
                mouse("c", "left", 100),
            ],
            enemy: vec![mouse("e", "right", 70), mouse("protected", "right", 100)],
            ..Default::default()
        };
        a.enemy[0].equipment.armor = 1;
        a.enemy[1].immunity_turns = 2;
        let c = TeamCmd {
            mice: vec![attack("a", "e"), attack("b", "e"), attack("c", "protected")],
            ..Default::default()
        };
        let projected = forecast(&a, &c);
        assert_eq!(projected[0].equipment.armor, 0);
        assert_eq!(projected[0].hp, 40);
        assert_eq!(projected[1], a.enemy[1]);
        assert_eq!(a.enemy[0].equipment.armor, 1);
    }
}
