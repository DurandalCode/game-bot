//! Regressions for defects confirmed against the test-server journal
//! (.game-bot/surveyor-test, rounds 18511-18548). Each test names the
//! journal evidence it reproduces.
use crate::api::Command;
use crate::engine::TeamCmd;
use crate::model::*;
use crate::params::Params;
use crate::tests::{open_world, put};

/// 237 of 237 recalled mice: action "recall", completed false, requested 0,
/// steps 0, alive false, position and facing of the recalled mouse.
#[test]
fn recall_result_matches_the_server() {
    let mut w = open_world(20);
    w.p = Params::test_server();
    put(&mut w, 0, "r1", (5, 5), Dir::Left);
    put(&mut w, 0, "r2", (7, 9), Dir::Down);
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), None]);
    let moves = &w.teams[0].last_moves;
    assert_eq!(moves.len(), 2);
    for (r, pos, facing) in [(&moves[0], [5, 5], "left"), (&moves[1], [7, 9], "down")] {
        assert_eq!(
            (r.action.as_str(), r.completed, r.alive, r.reason.as_str(), r.requested, r.steps, r.position, r.facing.as_str()),
            ("recall", false, false, "recalled", 0, 0, pos, facing),
            "{r:?}"
        );
    }
    assert_eq!(w.fate(0), Fate::Recalled);
}

/// local-123 keeps the engine of the sol-selection-100 experiment, but the
/// position of a recalled mouse is no longer [0, 0].
#[test]
fn recall_result_in_local_123_keeps_completed_and_reports_the_cell() {
    let mut w = open_world(20);
    put(&mut w, 0, "r", (6, 4), Dir::Right);
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), None]);
    let r = &w.teams[0].last_moves[0];
    assert!(r.completed);
    assert_eq!((r.position, r.facing.as_str()), ([6, 4], "right"));
}

/// 34 refusals "recall needs fewer than 3 active mice, the squad has 3";
/// 129 recalls with 1 or 2 mice accepted.
#[test]
fn recall_threshold_is_two_on_the_test_server() {
    let mut w = open_world(20);
    w.p = Params::test_server();
    for i in 0..3 {
        put(&mut w, 0, &format!("m{i}"), (5 + i, 5), Dir::Up);
    }
    w.refresh_vision();
    let cmd = Command { recall: true, ..Default::default() };
    let (reply, order) = w.submit(0, &cmd);
    assert_eq!(reply.errors, vec!["recall needs fewer than 3 active mice, the squad has 3".to_string()]);
    assert!(order.is_none());
    // even if fed to step directly, three mice are not recalled
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), None]);
    assert_eq!(w.on_map(0).count(), 3);
    // two are
    w.mice[2].alive = false;
    w.refresh_vision();
    let (reply, order) = w.submit(0, &cmd);
    assert!(reply.errors.is_empty());
    w.step(&[order, None]);
    assert_eq!(w.on_map(0).count(), 0);
    assert_eq!(Params::test_server().recall_threshold, 2);
    assert_eq!(Params::local_123().recall_threshold, 3, "legacy profile unchanged");
}

/// 18548 turn 78 -> 79: a fresh squad leaves its room in a column; every
/// mouse walks the whole path through cells its squadmates leave this turn.
#[test]
fn column_leaves_the_room_through_cells_vacated_this_turn() {
    let mut w = open_world(20);
    w.p = Params::test_server();
    // room x 6..8, y 11..13 (Spawn), corridor (7,10) Spawn, open floor above
    for y in 10..=13 {
        for x in 5..=9 {
            w.grid.set((x, y), Tile::Wall);
        }
    }
    for y in 11..=13 {
        for x in 6..=8 {
            w.grid.set((x, y), Tile::Spawn(0));
        }
    }
    w.grid.set((7, 10), Tile::Spawn(0));
    let ids = ["dd", "c9", "52", "58", "9e"];
    let starts = [(7, 13), (7, 12), (7, 10), (6, 11), (8, 11)];
    for (id, s) in ids.iter().zip(starts) {
        let m = put(&mut w, 0, id, s, Dir::Up);
        w.mice[m].left_spawn = false;
    }
    let paths: [&[(i32, i32)]; 5] = [
        &[(7, 12), (7, 11), (7, 10), (7, 9), (7, 8)],
        &[(7, 11), (7, 10), (7, 9), (7, 8), (7, 7)],
        &[(7, 9), (7, 8), (7, 7), (7, 6), (8, 6)],
        &[(7, 11), (7, 10), (7, 9), (7, 8), (6, 8)],
        &[(7, 11), (7, 10), (7, 9), (6, 9), (5, 9)],
    ];
    w.refresh_vision();
    let mice = ids.iter().zip(paths).map(|(id, p)| crate::tests::mv(id, p)).collect();
    w.step(&[Some(TeamCmd { recall: false, mice }), None]);
    let ends: Vec<_> = (0..5).map(|m| w.mice[m].pos).collect();
    assert_eq!(ends, vec![(7, 8), (7, 7), (8, 6), (6, 8), (5, 9)], "{:?}", w.teams[0].last_moves);
    assert!(w.teams[0].last_moves.iter().all(|r| r.completed && r.steps == 5));
    assert!(w.mice[..5].iter().all(|m| m.immunity == 4));
}

/// Shadow (tool) regression, 18548 turn 78 -> 79 as recorded: the fresh
/// squad's zone is the whole room and its door, not only the cells the mice
/// stand on, so the column that leaves it is predicted exactly.
#[test]
fn shadow_infers_the_whole_start_room() {
    let text = include_str!("../tests/fixtures/18548-t78-column.raw.jsonl");
    let journal = crate::shadow::read_journal(text);
    let rep = crate::shadow::replay_journal(&journal, &Params::test_server()).to_json();
    for field in ["position", "facing", "immunityTurns", "moves.completed", "moves.reason", "moves.steps"] {
        assert_eq!(rep["fields"][field]["unexplained"], 0, "{field}: {}", rep["fields"][field]);
        assert_eq!(rep["fields"][field]["matched"], 5, "{field}");
    }
}
