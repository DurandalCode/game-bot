//! Replay player-visible observations without contacting the arena.
//! This checks order legality, never counterfactual kills or score.
use game_bot_harness::{policy::Policy, surveyor::Surveyor};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    time::Instant,
};

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs_replay() {
    replay(Surveyor::customs2(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs21_replay() {
    replay(Surveyor::customs21(), json!({}));
    if let Some(path) = std::env::var_os("ESCAPE_CUSTOMS_STRATEGY") {
        let config: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(config["genome"].is_object());
        println!("replaying selected genome");
        replay(Surveyor::customs21(), config);
    }
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs22_replay() {
    replay(Surveyor::customs22(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs23_replay() {
    replay(Surveyor::customs23(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs24_replay() {
    replay(Surveyor::customs24(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs25_replay() {
    replay(Surveyor::customs25(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs26_replay() {
    replay(Surveyor::customs26(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs27_replay() {
    replay(Surveyor::customs27(), json!({}));
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn customs28_replay() {
    replay(Surveyor::customs28(), json!({}));
}

fn replay(policy: Surveyor, strategy: Value) {
    let file = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let config = policy.normalize_strategy(&strategy).unwrap();
    let mut elapsed = Vec::new();
    let mut rounds = HashSet::new();
    let mut attacks = 0;
    let mut recalls = 0;
    let mut orders = 0;
    let (mut steps, mut returns, mut move_count) = (0, 0, 0);
    let (mut comparable, mut changed_endpoint, mut changed_heading) = (0, 0, 0);
    let mut fingerprint = 0xcbf29ce484222325u64;
    let mut start_round = std::env::var("ESCAPE_START_ROUND").ok();
    let stop = std::env::var("ESCAPE_STOP_BEFORE_ROUND").ok();
    let mut stream = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).unwrap() == 0 || !line.ends_with('\n') {
            break;
        }
        let record: Value = serde_json::from_str(&line).unwrap();
        if record["event"] != "turn" {
            continue;
        }
        let a = &record["observation"];
        if stop.is_some() && stop.as_deref() == a["roundId"].as_str() {
            break;
        }
        if start_round.is_some() {
            if start_round.as_deref() != a["roundId"].as_str() {
                continue;
            }
            start_round = None;
        }
        if a["size"] != json!([823, 823]) {
            continue;
        }
        let start = Instant::now();
        let cmd = policy.turn(a, &config);
        elapsed.push(start.elapsed().as_micros());
        let repeated = policy.turn(a, &config);
        assert_eq!(cmd.should_submit, repeated.should_submit);
        assert_eq!(cmd.fallback, repeated.fallback);
        for b in cmd.fallback.bytes().chain([u8::from(cmd.should_submit)]) {
            fingerprint = (fingerprint ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
        rounds.insert(a["roundId"].as_str().unwrap().to_owned());
        let Some(mice) = a["mice"].as_array().filter(|v| !v.is_empty()) else {
            assert!(!cmd.should_submit);
            continue;
        };
        assert!(
            cmd.should_submit,
            "{} / {}: {}",
            a["roundId"], a["turnNo"], cmd.fallback
        );
        let body: Value = serde_json::from_str(&cmd.fallback).unwrap();
        let moves = body["mice"].as_array().unwrap();
        if body["recall"] == true {
            assert!(moves.is_empty() && mice.len() <= 2);
            recalls += 1;
            continue;
        }
        // Compare only ordinary moves on the same recorded input. The next
        // frame belongs to the real policy and cannot tell us a what-if score.
        let recorded = record["action"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let mut ids = HashSet::new();
        let mut landings = HashSet::new();
        assert_eq!(moves.len(), mice.len());
        for m in moves {
            orders += 1;
            assert!(ids.insert(m["id"].as_str().unwrap()));
            let own = mice.iter().find(|x| x["id"] == m["id"]).unwrap();
            let Some(path) = m["path"].as_array() else {
                assert!(m["facing"].is_string());
                assert!(landings.insert(own["position"].to_string()));
                continue;
            };
            let mut last = &own["position"];
            for q in path {
                assert_eq!(
                    (0..2)
                        .map(|i| q[i].as_i64().unwrap().abs_diff(last[i].as_i64().unwrap()))
                        .sum::<u64>(),
                    1
                );
                last = q;
            }
            if m["target"].is_string() {
                attacks += 1;
                let enemy = a["enemy"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["id"] == m["target"])
                    .unwrap();
                assert!(enemy["seenBy"].as_array().unwrap().contains(&m["id"]));
                assert_eq!(enemy["immunityTurns"], 0);
                assert_eq!(own["dashCooldown"], 0);
                assert_eq!(*last, enemy["position"]);
                let range = if m["boost"] == true {
                    assert!(own["pocket"]["cheese"].as_u64().unwrap() >= 1);
                    11
                } else {
                    8
                };
                assert!(path.len() - 1 <= range + 2 * usize::from(own["equipment"]["boots"] == 1));
                let prev = if path.len() == 1 {
                    &own["position"]
                } else {
                    &path[path.len() - 2]
                };
                assert!(landings.insert(prev.to_string()));
                let step = |i: usize| last[i].as_i64().unwrap() - prev[i].as_i64().unwrap();
                assert_eq!(
                    own["facing"],
                    match (step(0), step(1)) {
                        (1, 0) => "right",
                        (-1, 0) => "left",
                        (0, 1) => "down",
                        (0, -1) => "up",
                        _ => unreachable!(),
                    }
                );
            } else {
                assert!(landings.insert(last.to_string()));
                assert!(!path.is_empty() && path.len() <= own["speed"].as_u64().unwrap() as usize);
                move_count += 1;
                steps += path.len();
                returns +=
                    usize::from(path.len() >= 3 && path[path.len() - 3] == path[path.len() - 1]);
                if let Some(old) = recorded
                    .as_ref()
                    .and_then(|v| v["mice"].as_array())
                    .and_then(|xs| {
                        xs.iter()
                            .find(|o| o["id"] == m["id"] && !o["target"].is_string())
                    })
                    .and_then(|o| o["path"].as_array())
                    .filter(|p| !p.is_empty())
                {
                    let head = |p: &[Value]| {
                        let from = if p.len() == 1 {
                            &own["position"]
                        } else {
                            &p[p.len() - 2]
                        };
                        let to = &p[p.len() - 1];
                        [0, 1].map(|i: usize| to[i].as_i64().unwrap() - from[i].as_i64().unwrap())
                    };
                    comparable += 1;
                    changed_endpoint += usize::from(old.last() != path.last());
                    changed_heading += usize::from(head(old) != head(path));
                }
            }
        }
    }
    assert!(orders > 0 && attacks > 0);
    println!("moves={move_count} steps={steps} final_returns={returns} compared={comparable} endpoint_diff={changed_endpoint} heading_diff={changed_heading}");
    println!("fnv1a64={fingerprint:016x}");
    elapsed.sort_unstable();
    println!("rounds={} frames={} orders={orders} attacks={attacks} recalls={recalls} p99_us={} max_us={}",rounds.len(),elapsed.len(),elapsed[elapsed.len()*99/100],elapsed.last().unwrap());
}
