//! Offline replay. Reads a local journal only, with no network or new sender.
use game_bot_harness::{policy::Policy, surveyor::Surveyor};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};

#[test]
#[ignore = "set ESCAPE_JOURNAL and ESCAPE_ROUND to the test 56 observation log"]
fn flex_finds_a_safe_break_in_a_periodic_lane() {
    let log = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let rid = std::env::var("ESCAPE_ROUND").unwrap();
    let policy = Surveyor::experiment("tide-flex").unwrap();
    let cfg = json!({"round_turns":900,"first_turn":1});
    let (mut frames, mut decisions, mut exits, mut dangerous) = (0, 0, 0, 0);
    for line in BufReader::new(log).lines().map_while(Result::ok) {
        if !line.contains(&rid) || !line.contains("\"turn\"") {
            continue;
        }
        let Ok(r) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if r["round_id"] != rid || r["event"] != "turn" {
            continue;
        }
        let t = r["tick"].as_u64().unwrap();
        if t > 132 {
            break;
        }
        let a = &r["observation"];
        let turn = policy.turn(a, &cfg);
        if t < 50 {
            continue;
        }
        assert_eq!(r["submission"], "skipped_wait");
        frames += 1;
        if !turn.should_submit {
            continue;
        }
        decisions += 1;
        let cmd: Value = serde_json::from_str(&turn.fallback).unwrap();
        assert_ne!(cmd["recall"], true);
        for m in cmd["mice"].as_array().unwrap() {
            let Some(path) = m["path"].as_array() else {
                continue;
            };
            let mut start = a["mice"]
                .as_array()
                .unwrap()
                .iter()
                .find(|q| q["id"] == m["id"])
                .unwrap()["position"]
                .clone();
            assert!(path.len() <= 8);
            for p in path {
                assert_eq!(
                    (p[0].as_i64().unwrap() - start[0].as_i64().unwrap()).abs()
                        + (p[1].as_i64().unwrap() - start[1].as_i64().unwrap()).abs(),
                    1
                );
                start = p.clone();
                // Verified walls x=258 and x=269. A 6-step ball repeats every 3 ticks.
                if p[1] == 740 {
                    let x = p[0].as_i64().unwrap();
                    let danger = match t % 3 {
                        1 => 259..=264,
                        2 => 264..=268,
                        _ => 260..=266,
                    };
                    dangerous += usize::from(danger.contains(&x));
                }
            }
            if path.last().unwrap()[1].as_i64().unwrap() >= 741 {
                exits += 1;
                if exits <= 2 {
                    println!("exit turn {t} path {path:?}");
                }
            }
        }
    }
    println!("frames {frames} orders {decisions} paths_out {exits} danger {dangerous}");
    assert!(frames > 50 && exits > 0);
    assert_eq!(dangerous, 0);
}

// Phase at turn 228 repeats at 240 and 252. The old policy walked a
// 12-turn loop so it always reached the crossing in the same phase.
#[test]
#[ignore = "set ESCAPE_JOURNAL and ESCAPE_ROUND_57 to the test 57 observation log"]
fn flex_breaks_a_moving_loop_without_crossing_the_ball() {
    let log = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let rid = std::env::var("ESCAPE_ROUND_57").unwrap();
    let policy = Surveyor::experiment("tide-flex").unwrap();
    let cfg = json!({"round_turns":900,"first_turn":1});
    let (mut reversed, mut crossed, mut danger) = (0, 0, 0);
    for line in BufReader::new(log).lines().map_while(Result::ok) {
        if !line.contains(&rid) || !line.contains("\"turn\"") {
            continue;
        }
        let Ok(r) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if r["round_id"] != rid || r["event"] != "turn" {
            continue;
        }
        let t = r["tick"].as_u64().unwrap();
        if t > 276 {
            break;
        }
        let a = &r["observation"];
        let turn = policy.turn(a, &cfg);
        if t < 216 || !turn.should_submit {
            continue;
        }
        let cmd: Value = serde_json::from_str(&turn.fallback).unwrap();
        for m in cmd["mice"].as_array().into_iter().flatten() {
            let Some(path) = m["path"].as_array() else {
                continue;
            };
            let start = &a["mice"]
                .as_array()
                .unwrap()
                .iter()
                .find(|q| q["id"] == m["id"])
                .unwrap()["position"];
            if matches!(t, 229 | 241 | 253) && start[1] == 177 && path.iter().any(|q| q[1] == 185) {
                reversed += 1;
            }
            for p in path {
                if p[1] != 188 {
                    continue;
                }
                let x = p[0].as_i64().unwrap();
                // Only this known corridor has an observed three-phase cycle.
                if !(611..=620).contains(&x) {
                    continue;
                }
                let unsafe_x = match t % 3 {
                    0 => 611..=616,
                    1 => 612..=618,
                    _ => 616..=620,
                };
                danger += usize::from(unsafe_x.contains(&x));
                crossed += 1;
            }
        }
    }
    println!("corrected approaches {reversed} crossing cells {crossed} danger {danger}");
    assert!(reversed > 0 && crossed > 0);
    assert_eq!(danger, 0);
}
