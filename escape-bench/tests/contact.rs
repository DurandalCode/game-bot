use escape_bench::{
    api::{Arena, MouseDto},
    engine::TeamCmd,
    hunt::engage,
    pack::Patrol,
    params::Params,
    shadow::{world_from, Memory},
};
fn lane(distance: i32) -> Arena {
    let own = MouseDto {
        id: "own".into(),
        position: [1, 1],
        facing: "right".into(),
        speed: 5,
        hp: 100,
        ..Default::default()
    };
    let enemy = MouseDto {
        id: "foe".into(),
        position: [distance + 1, 1],
        facing: "right".into(),
        hp: 50,
        seen_by: Some(vec!["own".into()]),
        ..Default::default()
    };
    Arena {
        round_id: "test".into(),
        turn_no: 5,
        cells: (1..=distance + 1).map(|x| [x, 1]).collect(),
        mice: vec![own],
        enemy: vec![enemy],
        ..Default::default()
    }
}

#[test]
fn rejects_unseen_immune_blocked_and_cooling() {
    for case in 0..5 {
        let mut a = lane(5);
        match case {
            0 => a.enemy[0].seen_by = None,
            1 => a.enemy[0].immunity_turns = 1,
            2 => a.mice[0].dash_cooldown = 1,
            3 => {
                a.cells.remove(3);
            }
            _ => a.mice[0].facing = "left".into(),
        }
        let mut c = TeamCmd::default();
        engage(&a, &mut c, false);
        assert!(c.mice.is_empty());
    }
}

#[test]
fn finish_requires_sufficient_unarmored_damage() {
    for (hp, armor, facing, ok) in [
        (50, 0, "right", true),
        (51, 0, "right", false),
        (30, 1, "up", false),
        (21, 0, "left", false),
    ] {
        let mut a = lane(1);
        a.enemy[0].hp = hp;
        a.enemy[0].equipment.armor = armor;
        a.enemy[0].facing = facing.into();
        let mut c = TeamCmd::default();
        engage(&a, &mut c, true);
        assert_eq!(!c.mice.is_empty(), ok);
    }
}

#[test]
fn range_excludes_target_and_respects_boost_and_boots() {
    for (distance, cheese, boots, boost) in [
        (9, 0, 0, Some(false)),
        (10, 0, 0, None),
        (10, 1, 0, Some(true)),
        (11, 0, 1, Some(false)),
        (15, 1, 1, None),
    ] {
        let mut a = lane(distance);
        a.mice[0].pocket.cheese = cheese;
        a.mice[0].equipment.boots = boots;
        let mut c = TeamCmd::default();
        engage(&a, &mut c, false);
        assert_eq!(c.mice.first().map(|m| m.boost), boost);
        if boost.is_some() {
            let mut mem = Memory::default();
            mem.absorb(&a);
            let mut w = world_from(&a, &mem, &Params::default());
            w.step(&[Some(c)]);
            assert_eq!(w.teams[0].kills, 1);
        }
    }
}

#[test]
fn pack_prioritizes_an_attack_over_recall() {
    let mut a = lane(1);
    let mut pack = Patrol::default();
    let c = pack.decide(&a, 100);
    assert!(!c.recall);
    assert_eq!(c.mice.len(), 1);
    assert_eq!(c.mice[0].target.as_deref(), Some("foe"));
    a.enemy.clear();
    assert!(pack.decide(&a, 99).recall);
    a.mice.clear();
    assert!(!pack.decide(&a, 98).recall);
}

#[test]
fn server_recall_limit_is_exclusive() {
    let mut a = lane(10);
    a.enemy.clear();
    let mut pack = Patrol::default();
    for n in 1..=5 {
        a.mice = (0..n)
            .map(|i| MouseDto {
                id: i.to_string(),
                position: [1 + i, 1],
                speed: 5,
                facing: "right".into(),
                ..Default::default()
            })
            .collect();
        a.turn_no += 1;
        let c = pack.decide(&a, 100);
        assert_eq!(c.recall, n < 3);
        if !c.recall {
            assert_eq!(c.mice.len(), n as usize);
        }
    }
}

fn result(a: &mut Arena, reason: &str, action: &str, steps: u32, requested: u32) {
    a.turn_no += 1;
    a.moves = vec![escape_bench::api::MoveResult {
        action: action.into(),
        reason: reason.into(),
        mouse_id: "own".into(),
        steps,
        requested,
        position: a.mice[0].position,
        alive: true,
        ..Default::default()
    }];
}

#[test]
fn spawn_cut_after_partial_walk_blocks_dashes_and_resets_next_round() {
    let mut a = lane(5);
    let mut p = Patrol::default();
    let c = p.patrol(&a, false);
    assert_eq!(c.mice[0].path.as_ref().unwrap().len(), 4);
    a.mice[0].position = [3, 1];
    result(&mut a, "spawn", "move", 2, 4);
    let c = p.patrol(&a, false);
    assert!(!c.mice[0].path.as_ref().unwrap().contains(&[4, 1]));
    a.moves.clear();
    a.turn_no += 1;
    assert!(p.decide(&a, 100).recall);
    a.round_id = "new".into();
    assert!(p.decide(&a, 100).mice[0].target.is_some());
}

#[test]
fn blocked_dash_is_not_repeated_or_mistaken_for_a_blocked_target() {
    let mut a = lane(5);
    let mut p = Patrol::default();
    let c = p.decide(&a, 100);
    assert!(c.mice[0].target.is_some());
    result(&mut a, "spawn", "dash", 0, 4);
    assert!(p.decide(&a, 99).recall);
    a.mice[0].position = [5, 1];
    a.moves.clear();
    a.turn_no += 1;
    assert!(p.decide(&a, 98).mice[0].target.is_some());
}

#[test]
fn collision_forces_a_temporary_detour_and_stale_feedback_is_ignored() {
    let mut a = lane(5);
    a.enemy.clear();
    let mut p = Patrol::default();
    assert!(p.patrol(&a, false).mice[0].path.is_some());
    result(&mut a, "collision", "move", 0, 5);
    assert!(p.patrol(&a, false).mice[0].facing.is_some());
    a.moves.clear();
    a.turn_no += 2;
    assert!(p.patrol(&a, false).mice[0].path.is_some());
    result(&mut a, "spawn", "move", 0, 5);
    a.turn_no += 1;
    assert!(p.patrol(&a, false).mice[0].path.is_some());
}

// A narrow entrance blocked two front mice while the other two collided
// behind them. Re-plan all four orders after the leading mice report spawn.
#[test]
fn shared_spawn_door_is_avoided_by_the_whole_patrol() {
    let mut a = lane(5);
    a.enemy.clear();
    a.cells = (0..=9)
        .map(|x| [x, 1])
        .chain((0..4).map(|x| [x, 2]))
        .collect();
    a.mice = (0..4)
        .map(|x| MouseDto {
            id: x.to_string(),
            position: [x, 1],
            speed: 5,
            facing: "right".into(),
            ..Default::default()
        })
        .collect();
    let mut pack = Patrol::default();
    let original = pack.decide(&a, 100);
    let door = [4, 1];
    let lead = original.mice.iter().find(|m| m.id == "3").unwrap();
    let route = lead.path.as_ref().unwrap();
    assert_eq!(route[0], door);
    a.turn_no += 1;
    a.moves = vec![escape_bench::api::MoveResult {
        mouse_id: "3".into(),
        position: [3, 1],
        action: "move".into(),
        reason: "spawn".into(),
        requested: route.len() as u32,
        steps: 0,
        alive: true,
        ..Default::default()
    }];
    let rerouted = pack.decide(&a, 99);
    assert_eq!(rerouted.mice.len(), 4);
    assert!(rerouted
        .mice
        .iter()
        .all(|m| m.path.as_ref().is_some_and(|p| !p.contains(&door))));
}
