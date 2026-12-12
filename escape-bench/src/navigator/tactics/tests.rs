use super::*;
use crate::{
    api::{MoveResult, Pocket, TrapEventDto},
    engine::World,
    map::generate,
    model::{Rng, Tile},
    obs::observe,
};
fn mouse(id: &str, p: P2, coins: u32) -> MouseDto {
    MouseDto {
        id: id.into(),
        position: p,
        pocket: Pocket { coins, cheese: 0 },
        hp: 100,
        speed: 5,
        facing: "right".into(),
        ..Default::default()
    }
}
fn bank(p: P2) -> MoveResult {
    MoveResult {
        mouse_id: "banked".into(),
        action: "move".into(),
        position: p,
        completed: true,
        ..Default::default()
    }
}
fn scene() -> Arena {
    Arena {
        round_id: "r".into(),
        turn_no: 5,
        cells: (0..=12)
            .flat_map(|x| (0..=3).map(move |y| [x, y]))
            .collect(),
        ..Default::default()
    }
}
#[test]
fn customs_kills_collects_then_banks_in_the_engine() {
    let p = Params {
        squad_size: 2,
        ..Default::default()
    };
    let grid = generate(&p, &mut Rng::new(1)).grid;
    let mut w = World::new(p, grid, 3, "r".into());
    for id in ["us", "them"] {
        let t = w.add_team(id, id);
        assert!(w.spawn(t));
    }
    for x in 3..=10 {
        for y in 3..=8 {
            w.grid.set((x, y), Tile::Floor);
        }
    }
    w.grid.set((8, 5), Tile::Exit);
    for (m, pos) in w.mice.iter_mut().zip([(4, 5), (6, 4), (6, 5), (9, 8)]) {
        m.pos = pos;
        m.facing = Dir::Right;
        m.left_spawn = true;
        m.immunity = 0;
    }
    w.mice[2].hp = 20;
    w.mice[2].coins = 5;
    w.refresh_vision();
    let mut a = observe(&w, 0);
    a.moves.push(bank([8, 5]));
    let mut customs = Customs::default();
    let cmd = customs.decide(&a, 100);
    assert!(cmd
        .mice
        .iter()
        .any(|c| c.target.as_deref() == Some(&w.mice[2].id)));
    w.step(&[Some(cmd), None]);
    assert!(!w.mice[2].alive);
    let collector = w.on_map(0).find(|&i| w.mice[i].coins == 5).unwrap();
    assert_eq!(w.mice[collector].pos, (6, 5));
    assert_eq!(w.teams[0].kills, 1);
    let cmd = customs.decide(&observe(&w, 0), 99);
    w.step(&[Some(cmd), None]);
    assert_eq!(w.teams[0].coins_delivered, 5);
}
#[test]
fn hit_and_loot_can_operate_before_exit_and_rejects_armored_targets() {
    let mut a = scene();
    a.mice = vec![mouse("guard", [0, 0], 0), mouse("collector", [2, 1], 0)];
    let mut e = mouse("target", [2, 0], 4);
    e.hp = 20;
    e.seen_by = Some(vec!["guard".into()]);
    a.enemy = vec![e];
    assert!(HitAndLoot::default()
        .decide(&a, 100)
        .mice
        .iter()
        .any(|c| c.target.is_some()));
    assert!(Customs::default()
        .decide(&a, 100)
        .mice
        .iter()
        .all(|c| c.target.is_none()));
    a.enemy[0].equipment.armor = 1;
    assert!(HitAndLoot::default()
        .decide(&a, 100)
        .mice
        .iter()
        .all(|c| c.target.is_none()));
    a.enemy[0].equipment.armor = 0;
    a.mice[0].pocket.coins = 4;
    assert!(HitAndLoot::default()
        .decide(&a, 100)
        .mice
        .iter()
        .all(|c| c.target.is_none()));
}
#[test]
fn watch_releases_after_four_turns_and_never_uses_loaded_guard() {
    let mut a = scene();
    a.mice = vec![
        mouse("guard", [4, 1], 0),
        mouse("full", [3, 2], 5),
        mouse("extra", [0, 0], 0),
    ];
    a.moves.push(bank([6, 1]));
    a.enemy.push(mouse("foe", [7, 1], 4));
    let mut pol = Customs::default();
    for t in 5..=8 {
        a.turn_no = t;
        pol.decide(&a, 100);
        assert_eq!(pol.watched.as_ref().map(|x| x.0.as_str()), Some("guard"));
    }
    a.turn_no = 9;
    pol.decide(&a, 100);
    assert!(pol.watched.is_none());
    assert!(pol.rest_until > 9);
}
#[test]
fn scout_waits_for_rearm_attempts_once_then_resets() {
    let mut a = Arena {
        round_id: "r".into(),
        turn_no: 11,
        mice: vec![mouse("p", [0, 0], 0)],
        cells: (0..=4).map(|x| [x, 0]).chain([[4, 3], [5, 3]]).collect(),
        ..Default::default()
    };
    a.trap_events.push(TrapEventDto {
        kind: "teleport".into(),
        position: [3, 0],
        ..Default::default()
    });
    let mut p = TeleportScout::default();
    p.decide(&a, 100);
    a.trap_events.clear();
    a.turn_no = 15;
    p.decide(&a, 100);
    assert!(!p.attempted);
    a.turn_no = 16;
    a.mice[0].pocket.coins = 1;
    p.decide(&a, 100);
    assert!(!p.attempted);
    a.mice[0].pocket.coins = 0;
    let cmd = p.decide(&a, 100);
    assert!(p.attempted);
    assert_eq!(endpoint(&a, &cmd, "p"), [3, 0]);
    a.turn_no += 1;
    p.decide(&a, 100);
    assert!(p.attempted);
    a.mice.clear();
    p.decide(&a, 100);
    assert!(!p.attempted);
    a.round_id = "new".into();
    p.decide(&a, 100);
    assert!(p.portals.is_empty());
}
#[test]
fn trail_needs_two_distinct_couriers_then_probes_extension() {
    let mut p = CourierTrail::default();
    let mut a = scene();
    a.mice = vec![mouse("scout", [2, 1], 0)];
    for (t, id, x) in [(1, "one", 2), (2, "one", 3), (3, "two", 2), (4, "two", 3)] {
        a.turn_no = t;
        a.enemy = vec![mouse(id, [x, 1], 4)];
        let cmd = p.decide(&a, 100);
        if t < 4 {
            assert!(p.tried.is_empty());
        } else {
            assert_eq!(endpoint(&a, &cmd, "scout"), [6, 1]);
            assert!(!p.tried.is_empty());
        }
    }
    a.round_id = "fresh".into();
    a.turn_no = 0;
    p.decide(&a, 100);
    assert!(p.votes.is_empty());
}
#[test]
fn queue_banks_rich_mouse_while_second_takes_a_coin() {
    let mut a = scene();
    a.moves.push(bank([5, 1]));
    a.mice = vec![mouse("rich", [1, 1], 5), mouse("other", [4, 2], 2)];
    a.coins = vec![crate::api::Pile {
        position: [5, 2],
        amount: Some(2),
    }];
    let mut queue = ExitQueue::default();
    let cmd = queue.decide(&a, 100);
    assert_eq!(endpoint(&a, &cmd, "rich"), [5, 1]);
    assert_eq!(endpoint(&a, &cmd, "other"), [5, 2]);
    a.turn_no += 1;
    a.mice = vec![mouse("other", [5, 2], 4)];
    a.moves.clear();
    let cmd = queue.decide(&a, 99);
    assert_eq!(endpoint(&a, &cmd, "other"), [5, 1]);
}
#[test]
fn score_changes_choice_on_the_same_observation() {
    let mut a = scene();
    a.mice = vec![mouse("runner", [1, 1], 0)];
    a.coins = vec![crate::api::Pile {
        position: [5, 1],
        amount: Some(5),
    }];
    // An immediately reachable coin pile with an exposed endpoint; other paths are safe.
    a.enemy = vec![mouse("foe", [11, 1], 0)];
    a.enemy[0].speed = 3;
    let low = ScoreRisk::default().decide(&a, 100, 0);
    assert_eq!(endpoint(&a, &low, "runner"), [5, 1]);
    let high = ScoreRisk::default().decide(&a, 100, 200000);
    assert_ne!(endpoint(&a, &high, "runner"), [5, 1]);
    let late = ScoreRisk::default().decide(&a, 1, 0);
    assert_ne!(endpoint(&a, &late, "runner"), [5, 1]);
}
