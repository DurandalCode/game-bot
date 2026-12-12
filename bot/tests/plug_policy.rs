use game_bot_harness::contract::{
    Contract, LastMove, Observation, ObserveError, Reconciled, Submit,
};
use game_bot_harness::core::{Core, Counters, Shared};
use game_bot_harness::game::{Faults, Game, Settings};
use game_bot_harness::policy::{Plan, Policy, Status, Turn};
use game_bot_harness::store::{
    build_report, read_events, replay, Journal, Paths, Replay, Revisions,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct Market;

impl Policy for Market {
    fn normalize_strategy(&self, candidate: &Value) -> Result<Value, String> {
        candidate["bid"]
            .as_u64()
            .filter(|bid| *bid < 10)
            .map(|bid| json!({"bid": bid}))
            .ok_or_else(|| "bid must be 0..9".into())
    }

    fn turn(&self, state: &Value, strategy: &Value) -> Turn {
        let bid = format!("bid:{}", strategy["bid"]);
        Turn {
            fallback: "pass".into(),
            should_submit: state["market_open"] == true,
            candidates: vec![json!({"bid": strategy["bid"]})],
            safe_actions: vec![bid],
        }
    }

    fn search_budget(&self, _: &Value) -> Duration {
        Duration::from_millis(20)
    }

    fn plan(&self, _: &Value, strategy: &Value, _: Duration) -> Option<Plan> {
        Some(Plan {
            action: format!("bid:{}", strategy["bid"]),
            metrics: json!({"operation": "auction"}),
        })
    }

    fn status(&self, state: &Value) -> Status {
        Status {
            points: state["balance"].clone(),
            ..Status::default()
        }
    }
}

struct MarketContract {
    next_tick: i64,
    sends: Arc<Mutex<Vec<(i64, String)>>>,
}

impl Contract for MarketContract {
    fn name(&self) -> &'static str {
        "test-market"
    }

    fn observe(&mut self, after: i64, _: Duration) -> Result<Observation, ObserveError> {
        let tick = self.next_tick;
        assert_eq!(after, tick - 1);
        self.next_tick += 1;
        Ok(Observation {
            round_id: "auction".into(),
            tick,
            state: json!({"market_open": tick == 0, "balance": if tick == 0 { 0 } else { 6 }}),
            finished: tick == 2,
            deadline: Instant::now() + Duration::from_secs(2),
            last: (tick == 1).then(|| LastMove {
                tick: 0,
                action: "bid:7".into(),
                outcome: json!({"price": 7}),
                accepted: Some(true),
            }),
        })
    }

    fn submit(&mut self, observation: &Observation, action: &str, _: Duration) -> Submit {
        self.sends
            .lock()
            .unwrap()
            .push((observation.tick, action.into()));
        Submit::Unknown {
            error: "lost reply".into(),
        }
    }

    fn reconcile(&mut self, tick: i64, action: &str, next: Option<&Observation>) -> Reconciled {
        let last = next.unwrap().last.as_ref().unwrap();
        assert_eq!((tick, action), (last.tick, last.action.as_str()));
        Reconciled::Accepted
    }
}

#[test]
fn runs_a_non_snake_policy_through_send_reconcile_and_report() {
    let dir = std::env::temp_dir().join(format!(
        "dats-policy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    let paths = Paths::new(&dir, "market").unwrap();
    let core = Arc::new(Core {
        match_id: "market".into(),
        contract: "test-market".into(),
        policy: Box::new(Market),
        control_token: String::new(),
        journal: Mutex::new(Journal::open(&paths, vec![]).unwrap()),
        revisions: Mutex::new(Revisions::open(&paths, &json!({"bid": 1})).unwrap()),
        paths,
        shared: Mutex::new(Shared {
            status: "running".into(),
            stop: false,
            paused: false,
            round_id: None,
            tick: 0,
            points: Value::Null,
            scores: Value::Null,
            collisions: Value::Null,
            counts: Counters::default(),
            planning_ms: vec![],
            review_requested: false,
            pending: None,
            review_results: VecDeque::new(),
            next_review_id: 0,
            analyst_enabled: false,
        }),
        signal: Condvar::new(),
    });
    let _ = core
        .replace(1, &json!({"bid": 7}), "test", "change bid")
        .unwrap();
    let sends = Arc::new(Mutex::new(Vec::new()));
    let mut game = Game::new(
        core.clone(),
        Box::new(MarketContract {
            next_tick: 0,
            sends: sends.clone(),
        }),
        Settings {
            send_margin: Duration::from_millis(15),
            observe_wait: Duration::from_secs(1),
            review_every: 100,
            review_timeout: Duration::from_secs(1),
            faults: Faults::default(),
            max_turns: None,
        },
        Replay::default(),
    );
    assert_eq!(game.run().unwrap(), "finished");
    assert_eq!(*sends.lock().unwrap(), vec![(0, "bid:7".into())]);
    assert_eq!(core.status()["summary"]["accepted"], 1);
    let events = read_events(&core.paths.file(".jsonl")).unwrap();
    assert!(events
        .iter()
        .any(|event| event["event"] == "reconciled" && event["result"] == "accepted"));
    assert!(events
        .iter()
        .any(|event| event["event"] == "round_finished" && event["points"] == 6));
    let report = core.paths.file(".report.md");
    let expected_report = std::fs::read(&report).unwrap();
    std::fs::remove_file(&report).unwrap();
    build_report(&core.paths, &replay(&events).finished_rounds).unwrap();
    assert_eq!(std::fs::read(&report).unwrap(), expected_report);
    drop(game);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}
