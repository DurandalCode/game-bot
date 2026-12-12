//! Exercise the wire adapter on recorded observations. A replay checks the
//! commands, not the counterfactual score of a different path.
use escape_bench::convoy::Style;
use game_bot_harness::{policy::Policy, surveyor::Surveyor};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    time::Instant,
};

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn courier2_replay() {
    replay(Surveyor::courier2(), false);
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn convoy_replay() {
    for style in [
        Style::Balanced,
        Style::Fast,
        Style::Pulse,
        Style::Raid,
        Style::Wave,
    ] {
        println!("checking {style:?}");
        replay(Surveyor::convoy(style), true);
    }
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn tide_replay() {
    for &name in escape_bench::lineup::EXPERIMENTS {
        println!("checking {name}");
        replay(Surveyor::experiment(name).unwrap(), true);
    }
    replay(Surveyor::rotate25(&[]), true);
}

#[test]
#[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
fn rotation26_replay() {
    replay(Surveyor::experiment("tide-drive26").unwrap(), true);
    replay(Surveyor::rotate26(&[]), true);
}

fn replay(policy: Surveyor, combat: bool) {
    let file = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let mut attacks = 0;
    let mut recalls = 0;
    let config = policy.normalize_strategy(&json!({})).unwrap();
    let mut times = Vec::new();
    let mut orders = 0;
    let mut rounds = HashSet::new();
    let mut start_round = std::env::var("ESCAPE_START_ROUND").ok();
    let stop = std::env::var("ESCAPE_STOP_BEFORE_ROUND").ok();
    for line in BufReader::new(file).lines() {
        let rec: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let a = &rec["observation"];
        if stop.is_some() && stop.as_deref() == a["roundId"].as_str() {
            break;
        }
        if rec["event"] != "turn" || a["size"] != json!([823, 823]) {
            continue;
        }
        if start_round.is_some() {
            if start_round.as_deref() != a["roundId"].as_str() {
                continue;
            }
            start_round = None;
        }
        let start = Instant::now();
        let cmd = policy.turn(a, &config);
        times.push(start.elapsed().as_micros());
        let again = policy.turn(a, &config);
        assert_eq!(
            (cmd.should_submit, &cmd.fallback),
            (again.should_submit, &again.fallback)
        );
        rounds.insert(a["roundId"].as_str().unwrap().to_string());
        if !cmd.should_submit {
            continue;
        }
        let body: Value = serde_json::from_str(&cmd.fallback).unwrap();
        let mice = a["mice"].as_array().unwrap();
        if body["recall"] == true {
            assert!(combat && (1..=2).contains(&mice.len()));
            assert!(body["mice"].as_array().unwrap().is_empty());
            recalls += 1;
            continue;
        }
        let mut ids = HashSet::new();
        let mut destinations = HashSet::new();
        for c in body["mice"].as_array().unwrap() {
            let m = mice.iter().find(|m| m["id"] == c["id"]).unwrap();
            assert!(ids.insert(c["id"].as_str().unwrap()));
            assert!(c["target"].is_null() || (combat && c["path"].is_array()));
            let mut last = &m["position"];
            if let Some(path) = c["path"].as_array() {
                assert!(c["heal"].is_null());
                assert!(!path.is_empty());
                for q in path {
                    let dist: u64 = (0..2)
                        .map(|i| {
                            let x = q[i].as_i64().unwrap();
                            assert!((0..823).contains(&x));
                            x.abs_diff(last[i].as_i64().unwrap())
                        })
                        .sum();
                    assert_eq!(dist, 1);
                    last = q;
                }
                if c["target"].is_string() {
                    let target = a["enemy"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|e| e["id"] == c["target"])
                        .unwrap();
                    assert!(target["seenBy"].as_array().unwrap().contains(&c["id"]));
                    assert_eq!(target["immunityTurns"], 0);
                    assert_eq!(m["dashCooldown"], 0);
                    assert_eq!(*last, target["position"]);
                    let range = if c["boost"] == true {
                        assert!(m["pocket"]["cheese"].as_u64().unwrap() > 0);
                        11
                    } else {
                        8
                    };
                    assert!(
                        path.len() - 1 <= range + 2 * usize::from(m["equipment"]["boots"] == 1)
                    );
                    last = if path.len() == 1 {
                        &m["position"]
                    } else {
                        &path[path.len() - 2]
                    };
                    attacks += 1;
                } else {
                    assert!(path.len() <= m["speed"].as_u64().unwrap() as usize);
                }
            } else if let Some(heal) = c["heal"].as_u64() {
                assert!((1..=m["pocket"]["cheese"].as_u64().unwrap()).contains(&heal));
            } else {
                assert!(c["facing"].is_string());
            }
            assert!(destinations.insert(last.to_string()));
            orders += 1;
        }
        for m in mice {
            if !ids.contains(m["id"].as_str().unwrap()) {
                assert!(destinations.insert(m["position"].to_string()));
            }
        }
    }
    assert!(orders > 0);
    times.sort_unstable();
    println!(
        "{} rounds, {} frames, {orders} orders, {attacks} attacks, {recalls} recalls, p99={} us, max={} us",
        rounds.len(),
        times.len(),
        times[times.len() * 99 / 100],
        times.last().unwrap()
    );
}
