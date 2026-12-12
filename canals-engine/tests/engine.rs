use canals_engine::bots::SimpleBot;
use canals_engine::model::{ActionKind, Plan};
use canals_engine::rules::CanalsRules;
use canals_engine::runner::run_logical;
use canals_engine::scenario::Scenario;
use canals_engine::server::{Arena, Clock};

fn sc(seed: u64) -> Scenario {
    let names = SimpleBot::roster(11).into_iter().map(|b| b.name).collect();
    Scenario::generated(seed, 24, 18, names, 180, true)
}

#[test]
fn same_seed_same_match() {
    let (_, a) = run_logical(sc(7), &mut SimpleBot::roster(11), None);
    let (_, b) = run_logical(sc(7), &mut SimpleBot::roster(11), None);
    assert_eq!(a.final_scores, b.final_scores);
    let (_, c) = run_logical(sc(8), &mut SimpleBot::roster(11), None);
    assert_ne!(a.final_scores, c.final_scores);
}

#[test]
fn schedule_is_hidden_and_applies_from_its_tick() {
    let s = sc(3);
    let (&t_shift, _) = s.schedule.iter().next().unwrap();
    let mut eng = canals_engine::engine::Engine::new(s.clone(), Box::new(CanalsRules { p: s.params.clone() }), "logical");
    let n = eng.world.players.len();
    for _ in 0..t_shift {
        eng.step(&vec![None; n], &[], (0.0, 0.0));
    }
    assert_eq!(eng.world.rules.clay_yield, 5);
    let before = eng.world.points[0];
    eng.step(&vec![None; n], &[], (0.0, 0.0));
    assert_eq!(eng.world.rules.clay_yield, 1);
    assert_eq!(eng.world.points[0] - before, 1, "home (clay) pays the new yield on the shift tick");
    // the observation never contains rule values, only the statement
    let o = serde_json::to_value(eng.observe(0)).unwrap();
    assert!(o.get("rules").is_none());
    assert_eq!(o["ledger"][0]["key"], "clay_yield");
}

#[test]
fn http_contract_one_plan_per_tick_and_field_rename() {
    let mut s = sc(5);
    s.schedule.clear();
    s.schedule.insert(0, [("contract".to_string(), 2)].into_iter().collect());
    let (arena, creds) = Arena::new(s, Clock::Logical);
    let tok = &creds[0].1;
    let (c, v) = arena.handle("GET", "/api/arena", Some(tok), "");
    assert_eq!(c, 200);
    assert!(v.get("relays").is_some() && v.get("sites").is_none());
    let home = v["home"].clone();
    let at = serde_json::json!([home[0].as_i64().unwrap() + 1, home[1]]);
    let body = serde_json::json!({"tick": 0, "action": "link", "at": at}).to_string();
    let (_, r1) = arena.handle("POST", "/api/command", Some(tok), &body);
    assert_eq!(r1["code"], 0);
    assert!(r1["errors"].as_array().unwrap().is_empty());
    let (_, r2) = arena.handle("POST", "/api/command", Some(tok), &body);
    assert_eq!(r2["errors"][0], "command already submitted this turn");
    let stale = serde_json::json!({"tick": 3, "action": "hold"}).to_string();
    let (_, r3) = arena.handle("POST", "/api/command", Some(&creds[1].1), &stale);
    assert_eq!(r3["errors"][0], "stale tick");
    let (c4, _) = arena.handle("GET", "/api/arena", Some("nope"), "");
    assert_eq!(c4, 401);
    let _ = Plan::new(ActionKind::Hold, (0, 0));
}

#[test]
fn large_board_is_sparse() {
    let names = SimpleBot::roster(11).into_iter().map(|b| b.name).collect();
    let s = Scenario::generated(1, 378, 378, names, 5, false);
    let eng = canals_engine::engine::Engine::new(s.clone(), Box::new(CanalsRules { p: s.params.clone() }), "logical");
    assert!(eng.world.heap_bytes() < 64 * 1024);
}
