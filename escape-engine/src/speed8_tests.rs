//! Balance of training round 49 (2026-12-12): 8 steps a move without boots.
//! The profile is `test-server-7x8-speed8`; the speed-5 profiles must not move.
use crate::{
    bots::{decide, Policy},
    model::{Dir, Item, Pos},
    obs::observe,
    params::{Params, CURRENT_BALANCE, PROFILES, SPEED8_BALANCE},
    tests::{mv, open_world, put, run},
};

fn line(from: Pos, n: i32) -> Vec<Pos> {
    (1..=n).map(|k| (from.0 + k, from.1)).collect()
}

/// Moves mouse "a" from (2, 5) by `n` cells right under `p`; returns where it
/// ended and the move result's (requested, steps, completed, reason).
fn walk(p: Params, n: i32, boots: bool) -> (Pos, (u32, u32, bool, String)) {
    let mut w = open_world(40);
    w.p = p;
    let m = put(&mut w, 0, "a", (2, 5), Dir::Right);
    w.mice[m].eq.boots = boots;
    run(&mut w, vec![mv("a", &line((2, 5), n))], vec![]);
    let r = &w.teams[0].last_moves[0];
    (w.mice[m].pos, (r.requested, r.steps, r.completed, r.reason.clone()))
}

#[test]
fn speed8_moves_eight_cells_without_boots() {
    let (pos, (req, steps, done, _)) = walk(Params::test_server_7x8_speed8(), 8, false);
    assert_eq!(pos, (10, 5));
    assert_eq!((req, steps, done), (8, 8, true));
}

#[test]
fn speed8_rejects_nine_cells_without_boots_whole() {
    let (pos, (_, steps, done, reason)) = walk(Params::test_server_7x8_speed8(), 9, false);
    assert_eq!(pos, (2, 5), "an over-long path is refused, not cut to 8");
    assert_eq!((steps, done, reason.as_str()), (0, false, "invalid"));
}

#[test]
fn speed5_profiles_keep_the_old_limit() {
    for p in [Params::test_server_7x8(), Params::test_server_v2(), Params::test_server(), Params::default()] {
        assert_eq!(p.speed, 5);
        assert_eq!(walk(p.clone(), 5, false).0, (7, 5));
        assert_eq!(walk(p.clone(), 6, false).0, (2, 5));
        // boots: +2 in the old profiles (CONFIRMED round 48: speed 7 with boots)
        assert_eq!(walk(p.clone(), 7, true).0, (9, 5));
        assert_eq!(walk(p, 8, true).0, (2, 5));
    }
}

#[test]
fn speed8_boots_add_the_profile_bonus_on_top() {
    // ASSUMED: boots stay +2 (no boots were seen in rounds 49-50).
    let p = Params::test_server_7x8_speed8();
    assert_eq!(p.boots_bonus, 2);
    assert_eq!(walk(p.clone(), 10, true).0, (12, 5));
    assert_eq!(walk(p.clone(), 11, true).0, (2, 5));
    assert_eq!(walk(p, 9, true).0, (11, 5));
}

#[test]
fn speed8_boots_picked_up_this_turn_count_from_the_next() {
    let mut w = open_world(40);
    w.p = Params::test_server_7x8_speed8();
    let m = put(&mut w, 0, "a", (2, 5), Dir::Right);
    let mut ground = [0; 4];
    ground[Item::Boots.idx()] = 1;
    w.items.insert((10, 5), ground);
    run(&mut w, vec![mv("a", &line((2, 5), 9))], vec![]);
    assert_eq!(w.mice[m].pos, (2, 5), "9 cells with the boots lying on cell 8 is still too long");
    run(&mut w, vec![mv("a", &line((2, 5), 8))], vec![]);
    assert_eq!(w.mice[m].pos, (10, 5));
    assert!(w.mice[m].eq.boots);
    assert_eq!(w.speed(&w.mice[m]), 10);
    run(&mut w, vec![mv("a", &line((10, 5), 10))], vec![]);
    assert_eq!(w.mice[m].pos, (20, 5));
}

#[test]
fn speed8_does_not_change_dash_ranges() {
    // A dash is limited by dash_range (+ boots), not by the move speed.
    let p = Params::test_server_7x8_speed8();
    assert_eq!((p.dash_range, p.dash_boosted_range), (8, 11));
    for (gap, boots, hit) in [(8, false, true), (9, false, false), (10, true, true), (11, true, false)] {
        let mut w = open_world(40);
        w.p = p.clone();
        let a = put(&mut w, 0, "a", (2, 5), Dir::Right);
        w.mice[a].eq.boots = boots;
        let t = put(&mut w, 1, "t", (2 + gap + 1, 5), Dir::Right);
        let mut c = mv("a", &line((2, 5), gap + 1));
        c.target = Some("t".into());
        run(&mut w, vec![c], vec![]);
        assert_eq!(w.mice[t].hp < 100, hit, "gap {gap} boots {boots}");
    }
}

#[test]
fn speed8_observation_reports_the_profile_speed() {
    let mut w = open_world(40);
    w.p = Params::test_server_7x8_speed8();
    let a = put(&mut w, 0, "a", (2, 5), Dir::Right);
    put(&mut w, 0, "b", (2, 7), Dir::Right);
    w.mice[a].eq.boots = true;
    w.refresh_vision();
    let o = observe(&w, 0);
    let by: std::collections::HashMap<_, _> = o.mice.iter().map(|m| (m.id.as_str(), m.speed)).collect();
    assert_eq!((by["a"], by["b"]), (10, 8));
    w.p = Params::test_server_7x8();
    let o = observe(&w, 0);
    assert_eq!(o.mice.iter().find(|m| m.id == "b").unwrap().speed, 5);
}

#[test]
fn speed8_engine_bots_walk_up_to_the_profile_speed() {
    let mut w = open_world(40);
    w.p = Params::test_server_7x8_speed8();
    put(&mut w, 0, "a", (2, 5), Dir::Right);
    w.coins.insert((30, 5), 1);
    let field = w.grid.bfs(&[(30, 5)]);
    let cmd = decide(&w, 0, Policy::Collector, &field);
    assert_eq!(cmd.mice[0].path.as_ref().unwrap().len(), 8);
}

#[test]
fn speed8_profile_is_isolated() {
    let old = Params::test_server_7x8();
    let new = Params::load(Some(SPEED8_BALANCE)).unwrap();
    assert_eq!(CURRENT_BALANCE, "test-server-7x8", "the default balance is not switched");
    assert_eq!(Params::load(Some(CURRENT_BALANCE)).unwrap().speed, 5);
    assert_eq!((old.speed, new.speed), (5, 8));
    // nothing but speed differs from test-server-7x8
    let mut expected = serde_json::to_value(&old).unwrap();
    expected["speed"] = 8.into();
    assert_eq!(serde_json::to_value(&new).unwrap(), expected);
    // every registered name loads, and only the speed-8 one has speed 8
    for name in PROFILES {
        let p = Params::profile(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(p.speed, if name == SPEED8_BALANCE { 8 } else { 5 }, "{name}");
    }
    // a changed copy does not leak into the next load
    let mut tweaked = Params::load(Some(SPEED8_BALANCE)).unwrap();
    tweaked.speed = 3;
    assert_eq!(Params::load(Some(SPEED8_BALANCE)).unwrap().speed, 8);
    assert_eq!(Params::default().speed, 5);
    // a JSON config without the key keeps the local-123 value
    let p: Params = serde_json::from_str("{}").unwrap();
    assert_eq!(p.speed, 5);
}
