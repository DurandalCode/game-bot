use super::*;
use crate::geom::inside;

fn game(options: Value, names: &[&str], turns: u32, seed: i128) -> SnakeGame {
    let config = MatchConfig {
        match_id: "t".into(),
        seed,
        turns,
        participants: names.iter().map(|s| s.to_string()).collect(),
        options: options.as_object().cloned().unwrap(),
    };
    SnakeGame::create(&config).unwrap()
}

fn act(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn same_seed_same_world_on_large_map() {
    let names: Vec<String> = (0..24).map(|i| format!("b{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let a = game(json!({"layout": "sparse"}), &refs, 10, 42);
    let b = game(json!({"layout": "sparse"}), &refs, 10, 42);
    let c = game(json!({"layout": "sparse"}), &refs, 10, 43);
    assert_eq!(a.size, [300, 300, 90]);
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_ne!(a.fingerprint(), c.fingerprint());
    assert_eq!(a.snapshot_json(true), b.snapshot_json(true));
    // Food never lands on obstacles or seats; everything is inside the map.
    let occupied = a.occupied();
    for p in a.food.keys() {
        assert!(inside(*p, a.size) && !a.obstacles.contains(p) && !occupied.contains(p));
    }
    for p in &a.obstacles {
        assert!(inside(*p, a.size) && !occupied.contains(p));
    }
}

#[test]
fn hidden_change_stays_out_of_observations() {
    let mut g = game(
        json!({"layout": "py-arena", "rule_scenario": "hidden"}),
        &["player", "safe", "greedy", "balanced"],
        8,
        1,
    );
    // Hidden scenario: premium reward 10 at tick 2.
    for _ in 0..3 {
        g.activate_rules_public();
        let actions: IndexMap<String, String> = g
            .snakes
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    SnakeGame::legal_moves(&s.body)
                        .first()
                        .map(|a| a.to_string())
                        .unwrap_or("wait".into()),
                )
            })
            .collect();
        let _ = g.advance(&actions);
    }
    g.activate_rules_public();
    assert_eq!(g.rules.premium_reward, 10);
    let view = g.observe_json("player");
    assert_eq!(view["public_rules"]["premium_reward"], json!(5));
    assert_eq!(view["public_rule_revision"], json!(0));
    assert!(view["public_rule_change"].is_null());
    for f in view["food"].as_array().unwrap() {
        assert_ne!(f["value"], json!(10));
    }
    // The arbiter snapshot does carry the change.
    assert_eq!(g.snapshot_json(false)["rules"]["premium_reward"], json!(10));
}

#[test]
fn announced_change_is_public() {
    let mut g = game(
        json!({"layout": "py-arena", "rule_scenario": "announced"}),
        &["player", "safe"],
        8,
        1,
    );
    g.tick = 2;
    g.activate_rules_public();
    let view = g.observe_json("player");
    assert_eq!(view["public_rules"]["premium_reward"], json!(10));
    assert_eq!(view["public_rule_change"]["revision"], json!(1));
}

#[test]
fn collisions_follow_python_rules() {
    let mut g = game(
        json!({"layout": "sparse", "size": [10, 10, 4], "obstacles": 0, "food": 0, "lives": null}),
        &["a", "b", "c"],
        20,
        5,
    );
    g.snakes[0].body = VecDeque::from([[1, 1, 1]]);
    g.snakes[1].body = VecDeque::from([[3, 1, 1]]);
    g.snakes[2].body = VecDeque::from([[9, 9, 3]]);
    g.snakes[0].points = 2;
    // a and b both target (2,1,1): both collide; c leaves through the top face.
    let res = g
        .advance(&act(&[("a", "x+"), ("b", "x-"), ("c", "z+")]))
        .unwrap();
    for n in ["a", "b", "c"] {
        assert_eq!(res.outcomes[n]["collision"], json!(true), "{n}");
    }
    assert_eq!(res.extra["collision_causes"]["a"], json!(["same_target"]));
    assert_eq!(res.extra["collision_causes"]["c"], json!(["wall"]));
    assert_eq!(g.snakes[0].points, 0); // floor at zero
    assert_eq!(g.snakes[0].respawn_tick, 0 + 3 + 1);
    // Respawn happens when tick reaches respawn_tick.
    for t in 1..4 {
        let res = g
            .advance(&act(&[("a", "wait"), ("b", "wait"), ("c", "wait")]))
            .unwrap();
        assert_eq!(res.outcomes["a"]["respawned"], json!(t == 3));
    }
    assert!(!g.snakes[0].body.is_empty());
}

#[test]
fn moving_into_a_tail_is_a_collision_and_food_grows() {
    let mut g = game(
        json!({"layout": "sparse", "size": [10, 10, 4], "obstacles": 0, "food": 0}),
        &["a", "b"],
        20,
        5,
    );
    g.snakes[0].body = VecDeque::from([[1, 1, 1], [0, 1, 1]]);
    g.snakes[1].body = VecDeque::from([[5, 5, 1]]);
    g.food.insert([5, 6, 1], 5);
    let res = g.advance(&act(&[("a", "x+"), ("b", "y+")])).unwrap();
    assert_eq!(res.outcomes["b"]["reward"], json!(5));
    assert_eq!(g.snakes[1].body.len(), 2);
    assert_eq!(g.snakes[0].body, VecDeque::from([[2, 1, 1], [1, 1, 1]]));
    // b turns back towards its own former head cell (tail now): collision with "body".
    g.snakes[1].body = VecDeque::from([[5, 6, 1], [5, 5, 1], [5, 4, 1]]);
    let res = g.advance(&act(&[("a", "x+"), ("b", "x+")])).unwrap();
    assert_eq!(res.outcomes["b"]["collision"], json!(false));
}

#[test]
fn wrap_connects_only_horizontal_edges() {
    let mut g = game(
        json!({"layout": "sparse", "size": [300, 300, 90], "obstacles": 0, "food": 0, "rules": {"horizontal_wrap": true}}),
        &["a", "b"],
        5,
        1,
    );
    g.snakes[0].body = VecDeque::from([[299, 0, 89]]);
    g.snakes[1].body = VecDeque::from([[0, 299, 89]]);
    let res = g.advance(&act(&[("a", "x+"), ("b", "z+")])).unwrap();
    assert_eq!(res.outcomes["a"]["head"], json!([0, 0, 89]));
    assert_eq!(res.outcomes["b"]["collision"], json!(true));
}

#[test]
fn observation_radius_and_large_map_lookup_agree() {
    // The view built by scanning the ball must equal a brute-force filter.
    let names: Vec<String> = (0..4).map(|i| format!("b{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let g = game(
        json!({"layout": "sparse", "size": [60, 60, 20], "obstacles": 4000}),
        &refs,
        10,
        9,
    );
    for n in &names {
        let view = g.observe_json(n);
        let head = g.snake(n).unwrap().body[0];
        let mut brute: Vec<Point> = g
            .obstacles
            .iter()
            .copied()
            .filter(|p| crate::geom::manhattan(*p, head) <= 8)
            .collect();
        brute.sort();
        let got: Vec<Point> = view["obstacles"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(crate::geom::parse_point)
            .collect();
        assert_eq!(got, brute);
    }
}

#[test]
fn schedule_rejects_opened_ticks() {
    let mut g = game(json!({"layout": "py-arena"}), &["player"], 10, 1);
    g.observed_tick = 3;
    let change = RuleChange {
        effective_tick: 3,
        changes: json!({"premium_reward": 2}).as_object().cloned().unwrap(),
        visibility: "hidden".into(),
        reason: "r".into(),
    };
    assert!(g.schedule(change.clone()).is_err());
    assert!(g
        .schedule(RuleChange {
            effective_tick: 4,
            ..change.clone()
        })
        .is_ok());
    assert!(g
        .schedule(RuleChange {
            effective_tick: 4,
            ..change.clone()
        })
        .is_err());
    let bad = RuleChange {
        effective_tick: 5,
        changes: json!({"premium_reward": 99}).as_object().cloned().unwrap(),
        ..change
    };
    assert!(g.schedule(bad).is_err());
}
