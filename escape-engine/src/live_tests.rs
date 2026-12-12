//! Checks against the real test server (games-test.datsteam.dev, 2026-12-11).
//! Fixtures in tests/fixtures are journals recorded there: `*.raw.jsonl` is
//! the HTTP log (one line per GET /api/arena or POST /api/move), `*.jsonl` is
//! the bot journal of the same turns.
use crate::api::*;
use crate::engine::TeamCmd;
use crate::model::*;
use crate::params::Params;
use crate::shadow::{self, Memory};
use crate::tests::{mv, open_world, put, run};

/// A small test world with the test-server rules.
fn server_world(n: i32) -> crate::engine::World {
    let mut w = open_world(n);
    w.p = Params::test_server();
    w
}
use serde_json::Value;

const RAW: [&str; 2] = ["live2-escape-check.raw.jsonl", "live3-escape-check.raw.jsonl"];
const BOT: [&str; 2] = ["live2-escape-check.jsonl", "live3-escape-check.jsonl"];

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Bodies of every successful GET /api/arena in a raw log.
fn arena_bodies(name: &str) -> Vec<Value> {
    fixture(name)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["method"] == "GET" && v["status"] == 200)
        .filter_map(|v| v["response"].as_str().and_then(|s| serde_json::from_str(s).ok()))
        .collect()
}

// ------------------------------------------------------------ snapshots

#[test]
fn real_snapshots_parse_and_use_only_confirmed_keys() {
    let mut frames = 0;
    let mut with_cheese = 0;
    for name in RAW {
        for body in arena_bodies(name) {
            let a = Arena::parse(&body).unwrap_or_else(|e| panic!("{name} turn {}: {e}", body["turnNo"]));
            frames += 1;
            for k in body.as_object().unwrap().keys() {
                assert!(CONFIRMED_ARENA_KEYS.contains(&k.as_str()), "{name}: new top-level key {k}");
            }
            // cheese is a bare cell; no amount
            for c in body["cheese"].as_array().into_iter().flatten() {
                assert_eq!(c.as_array().unwrap().len(), 2, "{c}");
            }
            if !a.cheese.is_empty() {
                with_cheese += 1;
                assert!(a.cheese.iter().all(|p| p.amount.is_none()));
            }
            // never seen yet on the server
            assert!(a.coins.is_empty() && a.bags.is_empty() && a.boots.is_empty() && a.belts.is_empty() && a.armors.is_empty() && a.caps.is_empty());
            for t in &a.traps {
                assert_eq!(t.kind, "ball");
            }
            for e in &a.trap_events {
                assert_eq!(e.kind, "ball", "only balls left events in these logs");
            }
            for e in &a.enemy {
                assert!(e.team_id.is_some() && e.seen_by.as_ref().is_some_and(|s| !s.is_empty()));
                if let Some(w) = &e.walked {
                    assert!(!w.is_empty() && w.len() <= 4 && *w.last().unwrap() == e.position, "walked ends on the enemy's cell");
                }
            }
        }
    }
    assert_eq!(frames, 50, "every successful GET /api/arena of both logs parses");
    assert!(with_cheese >= 10, "{with_cheese}");
}

#[test]
fn old_cheese_type_dropped_real_frames() {
    // the former wire type, Vec<[i32; 3]>, cannot read the server's [[x, y]]
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct Old {
        cheese: Vec<[i32; 3]>,
    }
    let bodies: Vec<Value> = RAW.iter().flat_map(|n| arena_bodies(n)).filter(|b| b.get("cheese").is_some()).collect();
    assert!(!bodies.is_empty());
    for b in &bodies {
        assert!(serde_json::from_value::<Old>(b.clone()).is_err());
        assert!(Arena::parse(b).is_ok());
    }
}

#[test]
fn pile_accepts_both_forms_for_cheese_and_coins() {
    let a: Arena = serde_json::from_str(
        r#"{"cheese":[[220,808],[3,4,2],{"position":[5,6],"amount":3}],
            "coins":[[1,2],[7,8,5],{"position":[9,9],"count":1}]}"#,
    )
    .unwrap();
    assert_eq!(a.cheese, vec![Pile::at(220, 808), Pile { position: [3, 4], amount: Some(2) }, Pile { position: [5, 6], amount: Some(3) }]);
    assert_eq!(a.coins[0], Pile::at(1, 2));
    assert_eq!(a.coins[1].amount, Some(5));
    assert_eq!(a.coins[2].amount_or_one(), 1);
    assert_eq!(a.cheese[0].amount_or_one(), 1, "ASSUMPTION: a bare cell is one piece");
    // a bare cell is written back as a bare cell
    assert_eq!(serde_json::to_string(&Pile::at(220, 808)).unwrap(), "[220,808]");
    assert_eq!(serde_json::to_string(&a.coins[1]).unwrap(), "[7,8,5]");
    // garbage is still an error, and the error names the field
    let bad: Value = serde_json::from_str(r#"{"turnNo":1,"cheese":[[1]]}"#).unwrap();
    assert!(Arena::parse(&bad).unwrap_err().contains("cheese"));
}

#[test]
fn local_observation_writes_cheese_as_the_server_does() {
    let mut w = server_world(12);
    put(&mut w, 0, "a", (3, 5), Dir::Right);
    w.cheese.insert((6, 5), 1);
    w.refresh_vision();
    let wire = serde_json::to_value(crate::obs::observe(&w, 0)).unwrap();
    assert_eq!(wire["cheese"], serde_json::json!([[6, 5]]));
}

// ------------------------------------------------------------ shadow

#[test]
fn shadow_on_live_logs_has_no_drops_and_every_fog_has_a_witness() {
    for name in RAW.iter().chain(&BOT) {
        let j = shadow::read_journal(&fixture(name));
        assert!(j.unparsed.is_empty(), "{name}: {:?}", j.unparsed);
        let rep = shadow::replay_journal(&j, &Params::test_server());
        let out = rep.to_json();
        // every skip has a named cause, none is a parse failure
        for (why, _) in &rep.skipped_reasons {
            assert!(matches!(*why, "command_unconfirmed" | "next_turn_missing" | "no_next_frame"), "{name}: {why}");
        }
        assert_eq!(out["fog_without_concrete_cause"], 0, "{name}: {out}");
        for (field, f) in &rep.fields {
            assert_eq!(f.unexplained, 0, "{name} {field}: {:?}", f.examples);
        }
        let hp = &rep.fields["hp"];
        assert!(hp.explained.keys().all(|k| matches!(*k, "ball_hit" | "enemy_dash")), "{name}: {:?}", hp.explained);
        let im = &rep.fields["immunityTurns"];
        assert!(im.explained.keys().all(|k| *k == "spawn_status_unknown"), "{name}: {:?}", im.explained);
        if name.contains("raw") {
            assert!(rep.api.checked >= 19 && rep.api.matched == rep.api.checked, "{name}: {:?}", rep.api.examples);
        }
    }
    let live2 = shadow::replay_journal(&shadow::read_journal(&fixture(RAW[0])), &Params::test_server());
    let live3 = shadow::replay_journal(&shadow::read_journal(&fixture(RAW[1])), &Params::test_server());
    assert_eq!((live2.pairs, live2.skipped), (16, 4));
    assert_eq!((live3.pairs, live3.skipped), (29, 1));
    // the journal starts mid-expedition: no invented spawn damage or immunity
    assert_eq!(live3.fields["immunityTurns"].matched, live3.fields["immunityTurns"].checked);
    assert!(live3.fields["hp"].matched + 2 >= live3.fields["hp"].checked);
}

#[test]
fn shadow_learns_spawn_cells_and_teleports_from_move_reasons() {
    let j = shadow::read_journal(&fixture(RAW[0]));
    let mut mem = Memory::default();
    let mut prev: Option<&shadow::Frame> = None;
    for f in &j.frames {
        mem.absorb(&f.arena);
        if let Some(p) = prev {
            mem.learn_transition(&p.arena, p.command.as_ref(), &f.arena);
        }
        prev = Some(f);
    }
    // 370a was cut before (199,813) with reason "spawn"
    assert!(mem.spawn_cells.contains(&(199, 813)));
    // cfe7 walked two steps onto (200,783) and was teleported
    assert_eq!(mem.traps.get(&(200, 783)).map(|t| t.0), Some(TrapKind::Teleport));
    // the mice that left the start zone are known as out of it
    assert!(mem.left_spawn.len() >= 5);
}

// ------------------------------------------------------------ POST /api/move

fn reply(errors: &[&str]) -> PublicError {
    PublicError { code: 0, errors: errors.iter().map(|s| s.to_string()).collect() }
}

#[test]
fn move_validation_matches_server_texts() {
    let mut w = server_world(20);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 1, "e", (9, 5), Dir::Left); // seen by a
    put(&mut w, 1, "hidden", (3, 5), Dir::Up); // behind a's back
    w.mice[0].cheese = 1;
    w.refresh_vision();
    let check = |body: &str, want: &[&str]| {
        let cmd: Command = serde_json::from_str(body).unwrap();
        let got = w.validate_command(0, &cmd);
        assert_eq!(got, reply(want), "{body}");
        // always the same envelope
        let v = serde_json::to_value(&got).unwrap();
        assert_eq!(v["code"], 0);
        assert!(v["errors"].is_array());
    };
    check(r#"{"mice":[]}"#, &["empty command: no mouse paths provided"]);
    check(r#"{}"#, &["empty command: no mouse paths provided"]);
    check(r#"{"mice":[{"id":"a","heal":2}]}"#, &["heal 2 exceeds 1 cheese in the pocket"]);
    check(r#"{"mice":[{"id":"a","heal":1}]}"#, &[]);
    check(r#"{"mice":[{"id":"a","target":"hidden","path":[[4,5],[3,5]],"boost":true}]}"#, &["target is not an enemy visible to this mouse"]);
    check(r#"{"mice":[{"id":"a","target":"nobody","path":[[6,5]]}]}"#, &["target is not an enemy visible to this mouse"]);
    check(r#"{"mice":[{"id":"a","path":[[6,5]],"boost":true}]}"#, &["boost is only for a dash"]);
    check(r#"{"mice":[{"id":"a","target":"e","path":[[6,5],[7,5],[8,5],[9,5]]}]}"#, &[]);
    // unknown fields are ignored without a word
    check(r#"{"mice":[{"id":"a","path":[[6,5]],"sprint":true}],"note":"x"}"#, &[]);
    // the facing command of the logs
    check(r#"{"mice":[{"id":"a","facing":"up"}]}"#, &[]);
}

#[test]
fn path_with_a_gap_is_accepted_silently_and_the_mouse_stays() {
    let mut w = server_world(20);
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.refresh_vision();
    let cmd: Command = serde_json::from_str(r#"{"mice":[{"id":"a","path":[[1,1]]}]}"#).unwrap();
    let (rep, order) = w.submit(0, &cmd);
    assert_eq!(rep, reply(&[]));
    w.step(&[order, None]);
    assert_eq!(w.mice[m].pos, (5, 5));
    // a refused body is not played at all
    w.mice[m].cheese = 0;
    let bad: Command = serde_json::from_str(r#"{"mice":[{"id":"a","heal":1},{"id":"a","path":[[6,5]]}]}"#).unwrap();
    let (rep, order) = w.submit(0, &bad);
    assert_eq!(rep, reply(&["heal 1 exceeds 0 cheese in the pocket"]));
    assert!(order.is_none());
}

// ------------------------------------------------------------ moves[].reason

#[test]
fn move_reasons_match_server_values() {
    // the values the server used in these logs
    let mut reasons = std::collections::BTreeSet::new();
    let mut actions = std::collections::BTreeSet::new();
    for name in RAW {
        for b in arena_bodies(name) {
            for r in b["moves"].as_array().into_iter().flatten() {
                reasons.insert(r["reason"].as_str().unwrap_or("").to_string());
                actions.insert(r["action"].as_str().unwrap().to_string());
            }
        }
    }
    assert_eq!(reasons.into_iter().collect::<Vec<_>>(), ["", "collision", "spawn", "teleport", "trap"]);
    assert_eq!(actions.into_iter().collect::<Vec<_>>(), ["move", "turn"]);

    // spawn: cut before entering a start zone from outside; steps count what
    // was walked, the head follows the last step or stays
    let mut w = server_world(20);
    w.grid.set((8, 5), Tile::Spawn(1));
    let m = put(&mut w, 0, "a", (5, 5), Dir::Up);
    run(&mut w, vec![mv("a", &[(6, 5), (7, 5), (8, 5), (9, 5)])], vec![]);
    let r = w.teams[0].last_moves[0].clone();
    assert_eq!((r.action.as_str(), r.requested, r.steps, r.completed, r.reason.as_str(), r.position, r.facing.as_str()), ("move", 4, 2, false, "spawn", [7, 5], "right"));
    w.mice[m].facing = Dir::Up;
    run(&mut w, vec![mv("a", &[(8, 5)])], vec![]);
    let r = w.teams[0].last_moves[0].clone();
    assert_eq!((r.steps, r.reason.as_str(), r.facing.as_str()), (0, "spawn", "up"));

    // teleport: steps include the trap cell, no trapEvent
    let mut w = server_world(30);
    w.traps.push(StaticTrap { kind: TrapKind::Teleport, pos: (7, 5), active_from: 0 });
    put(&mut w, 0, "a", (5, 5), Dir::Up);
    run(&mut w, vec![mv("a", &[(6, 5), (7, 5), (8, 5), (9, 5)])], vec![]);
    let r = w.teams[0].last_moves[0].clone();
    assert_eq!((r.steps, r.completed, r.reason.as_str(), r.alive, r.facing.as_str()), (2, false, "teleport", true, "right"));
    assert!(w.teams[0].last_trap_events.is_empty(), "the server sends no trapEvent for a teleport");
    let (dx, dy) = (r.position[0] - 7, r.position[1] - 5);
    assert!(dx * dx + dy * dy <= 100 && r.position != [7, 5]);

    // a ball that kills: reason "trap", all steps walked; trapEvent at the
    // collision cell. A ball that only hurts leaves the move complete.
    for (hp, reason, completed, alive) in [(25, "trap", false, false), (100, "", true, true)] {
        let mut w = server_world(30);
        w.balls.push(Ball { pos: (3, 9), dir: Dir::Right, active_from: 0 });
        let m = put(&mut w, 0, "a", (8, 4), Dir::Down);
        w.mice[m].hp = hp;
        run(&mut w, vec![mv("a", &[(8, 5), (8, 6), (8, 7), (8, 8), (8, 9)])], vec![]);
        let r = w.teams[0].last_moves[0].clone();
        assert_eq!((r.steps, r.reason.as_str(), r.completed, r.alive), (5, reason, completed, alive));
        let ev = &w.teams[0].last_trap_events;
        assert_eq!((ev.len(), ev[0].kind.as_str(), ev[0].position), (1, "ball", [8, 9]));
        // HYPOTHESIS: the ball stops on the collision cell, disarmed
        assert_eq!((w.balls[0].pos, w.balls[0].dir, w.balls[0].active_from), ((8, 9), Dir::Right, 6));
    }

    // collision: the longer claim to an end cell steps back
    let mut w = server_world(20);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 1, "e", (8, 4), Dir::Down);
    run(&mut w, vec![mv("a", &[(6, 5), (7, 5), (8, 5)])], vec![mv("e", &[(8, 5)])]);
    let r = w.teams[0].last_moves[0].clone();
    assert_eq!((r.steps, r.reason.as_str(), r.completed, r.position), (2, "collision", false, [7, 5]));

    // a facing command: action "turn", nothing requested
    let mut w = server_world(20);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let turn = MouseCmd { id: "a".into(), facing: Some("down".into()), ..Default::default() };
    run(&mut w, vec![turn], vec![]);
    let r = w.teams[0].last_moves[0].clone();
    assert_eq!((r.action.as_str(), r.requested, r.steps, r.completed, r.reason.as_str(), r.facing.as_str()), ("turn", 0, 0, true, "", "down"));
}

// ------------------------------------------------------------ timers, balls, walked

#[test]
fn immunity_shows_four_after_the_exit_turn_then_counts_down() {
    let mut w = server_world(20);
    w.grid.set((5, 5), Tile::Spawn(0));
    w.grid.set((5, 6), Tile::Spawn(0));
    let m = put(&mut w, 0, "a", (5, 6), Dir::Up);
    w.mice[m].left_spawn = false;
    run(&mut w, vec![mv("a", &[(5, 5)])], vec![]);
    assert_eq!(w.mice[m].immunity, 0, "still in the zone");
    run(&mut w, vec![mv("a", &[(5, 4), (5, 3)])], vec![]);
    let mut shown = vec![crate::obs::observe(&w, 0).mice[0].immunity_turns];
    for _ in 0..5 {
        run(&mut w, vec![], vec![]);
        shown.push(crate::obs::observe(&w, 0).mice[0].immunity_turns);
    }
    // as on the server: 4, 3, 2, 1, 0 (live2, turns 713..717)
    assert_eq!(shown, vec![4, 3, 2, 1, 0, 0]);
}

#[test]
fn ball_speed_fits_server_sightings() {
    // consecutive sightings of the same ball in the logs: (turn, cell, facing)
    let seen = [
        ((733, (216, 794), Dir::Up), (734, (216, 788), Dir::Up)),
        ((763, (216, 800), Dir::Down), (764, (216, 806), Dir::Down)),
        ((765, (216, 806), Dir::Up), (766, (216, 800), Dir::Up)),
        ((781, (216, 778), Dir::Up), (782, (216, 778), Dir::Down)),
        ((782, (216, 778), Dir::Down), (784, (216, 790), Dir::Down)),
    ];
    let mut mem = Memory::default();
    for name in RAW {
        for b in arena_bodies(name) {
            mem.absorb(&Arena::parse(&b).unwrap());
        }
    }
    let roll = |speed: usize, (t0, q, d): (u32, Pos, Dir), t1: u32| {
        let mut p = Params::test_server();
        p.ball_speed = speed;
        let a = Arena { round_id: mem.round_id.clone(), turn_no: t0, ..Default::default() };
        let mut w = shadow::world_hypothetical(&a, &mem, &p);
        w.balls.push(Ball { pos: q, dir: d, active_from: 0 });
        for _ in t0..t1 {
            w.step(&[Some(TeamCmd::default())]);
        }
        (w.balls[0].pos, w.balls[0].dir)
    };
    for (from, (t1, q1, d1)) in seen {
        assert_eq!(roll(Params::test_server().ball_speed, from, t1), (q1, d1), "{from:?}");
        assert_ne!(roll(4, from, t1), (q1, d1), "the rules' 4 cells/turn do not fit {from:?}");
    }
}

#[test]
fn enemy_walked_is_last_turn_cells_from_its_start() {
    let mut w = server_world(20);
    put(&mut w, 0, "a", (10, 18), Dir::Up);
    put(&mut w, 1, "far", (3, 3), Dir::Right);
    put(&mut w, 1, "near", (14, 3), Dir::Down);
    put(&mut w, 1, "still", (17, 10), Dir::Left);
    run(&mut w, vec![], vec![mv("far", &[(4, 3), (5, 3), (6, 3), (7, 3), (8, 3)]), mv("near", &[(14, 4), (15, 4)])]);
    let a = crate::obs::observe(&w, 0);
    let walked = |id: &str| a.enemy.iter().find(|e| e.id == id).map(|e| e.walked.clone());
    // start + 5 steps: the last four cells
    assert_eq!(walked("far"), Some(Some(vec![[5, 3], [6, 3], [7, 3], [8, 3]])));
    // start + 2 steps
    assert_eq!(walked("near"), Some(Some(vec![[14, 3], [14, 4], [15, 4]])));
    // seen, did not move: no walked
    assert_eq!(walked("still"), Some(None));
    assert!(a.mice.iter().all(|m| m.walked.is_none()), "own mice carry no walked");
}
