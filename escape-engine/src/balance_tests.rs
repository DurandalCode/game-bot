//! The 12 December announcement changes squad size and immunity duration only.
use crate::{
    model::{Dir, Tile},
    obs::observe,
    params::{Params, CURRENT_BALANCE},
    tests::{mv, open_world, put, run},
};

#[test]
fn balance_7x8_preserves_historical_profiles_and_other_rules() {
    let old = Params::test_server_v2();
    assert_eq!((old.squad_size, old.immunity_turns), (5, 5));
    let now = Params::load(Some(CURRENT_BALANCE)).unwrap();
    let mut expected = serde_json::to_value(old).unwrap();
    expected["squad_size"] = 7.into();
    expected["immunity_turns"] = 8.into();
    assert_eq!(serde_json::to_value(now).unwrap(), expected);
}

#[test]
fn balance_7x8_exit_counts_once_and_timer_expires() {
    let mut w = open_world(20);
    w.p = Params::test_server_7x8();
    w.grid.set((5, 5), Tile::Spawn(0));
    let m = put(&mut w, 0, "a", (5, 5), Dir::Up);
    w.mice[m].left_spawn = false;
    run(&mut w, vec![], vec![]);
    assert_eq!(w.mice[m].immunity, 0);
    run(&mut w, vec![mv("a", &[(5, 4), (5, 3)])], vec![]);
    for expected in [7, 6, 5, 4, 3, 2, 1, 0, 0] {
        assert_eq!(observe(&w, 0).mice[0].immunity_turns, expected);
        run(&mut w, vec![], vec![]);
    }
}

#[test]
fn balance_7x8_first_attack_ends_immunity() {
    let mut w = open_world(20);
    w.p = Params::test_server_7x8();
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    let enemy = put(&mut w, 1, "b", (6, 5), Dir::Right);
    w.mice[m].immunity = 7;
    let mut hit = mv("a", &[(6, 5)]);
    hit.target = Some("b".into());
    run(&mut w, vec![hit], vec![]);
    assert_eq!(w.mice[enemy].hp, 50);
    assert_eq!(w.mice[m].immunity, 0);
}
