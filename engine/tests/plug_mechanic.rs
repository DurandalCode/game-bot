//! A toy mechanic implemented outside the crate runs through the unchanged
//! core (in-process runner and HTTP arena). This is the shape the DatsEscape
//! module will have.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use dats_engine::arena::{self, ArenaOptions, Clock};
use dats_engine::mechanic::{GameState, RuleChange, TickResolution};
use indexmap::IndexMap;
use serde_json::{json, Value};

/// Each participant guesses a number 0..=9 per tick; the hidden target scores 1.
struct Guess {
    tick: u32,
    turns: u32,
    target: i64,
    scores: IndexMap<String, i64>,
    scheduled: Vec<RuleChange>,
}

impl GameState for Guess {
    fn mechanic(&self) -> &'static str {
        "guess"
    }
    fn match_id(&self) -> &str {
        "guess-1"
    }
    fn seed(&self) -> i128 {
        1
    }
    fn tick(&self) -> u32 {
        self.tick
    }
    fn turns(&self) -> u32 {
        self.turns
    }
    fn map(&self) -> Value {
        json!("none")
    }
    fn lives(&self) -> Option<u32> {
        None
    }
    fn participants(&self) -> Vec<String> {
        self.scores.keys().cloned().collect()
    }
    fn activate_rules(&mut self) -> Option<Value> {
        let idx = self
            .scheduled
            .iter()
            .position(|c| c.effective_tick == self.tick)?;
        let c = self.scheduled.remove(idx);
        self.target = c.changes["target"].as_i64().unwrap();
        Some(json!({"effective_tick": self.tick, "changes": c.changes, "visibility": c.visibility}))
    }
    fn mark_observed(&mut self) {}
    fn schedule(&mut self, change: RuleChange) -> Result<()> {
        self.scheduled.push(change);
        Ok(())
    }
    fn scheduled(&self) -> Vec<RuleChange> {
        self.scheduled.clone()
    }
    fn snapshot(&self, _: bool) -> Value {
        json!({"tick": self.tick, "target": self.target, "scores": self.scores})
    }
    fn observe(&self, p: &str) -> Value {
        json!({"tick": self.tick, "points": self.scores[p]})
    }
    fn needs_command(&self, _: &str) -> bool {
        true
    }
    fn eliminated(&self, _: &str) -> bool {
        false
    }
    fn validate_command(&self, _: &str, a: &Value) -> Result<(), &'static str> {
        match a.as_i64() {
            Some(0..=9) => Ok(()),
            _ => Err("illegal"),
        }
    }
    fn fallback_command(&self, _: &str, previous: Option<&Value>) -> Value {
        previous.cloned().unwrap_or(json!(0))
    }
    fn idle_command(&self, _: &str) -> Value {
        json!(0)
    }
    fn remembers(&self, _: &Value) -> bool {
        true
    }
    fn resolve(&mut self, actions: &IndexMap<String, Value>) -> Result<TickResolution> {
        let mut outcomes = IndexMap::new();
        for (p, a) in actions {
            let hit = a.as_i64() == Some(self.target);
            *self.scores.get_mut(p).unwrap() += hit as i64;
            outcomes.insert(p.clone(), json!({"hit": hit}));
        }
        self.tick += 1;
        Ok(TickResolution {
            outcomes,
            extra: IndexMap::new(),
            arbiter: vec![],
        })
    }
    fn fingerprint(&self) -> String {
        "guess".into()
    }
    fn progress(&self) -> Value {
        json!({"tick": self.tick})
    }
    fn summarize(&self, _: &Path) -> Result<Value> {
        Ok(json!({"scores": self.scores}))
    }
    fn scores(&self) -> IndexMap<String, i64> {
        self.scores.clone()
    }
}

fn guess() -> Box<dyn GameState> {
    let mut g = Guess {
        tick: 0,
        turns: 20,
        target: 3,
        scores: IndexMap::new(),
        scheduled: vec![],
    };
    for n in ["a", "b"] {
        g.scores.insert(n.into(), 0);
    }
    g.schedule(RuleChange {
        effective_tick: 10,
        changes: json!({"target": 7}).as_object().cloned().unwrap(),
        visibility: "hidden".into(),
        reason: "hidden".into(),
    })
    .unwrap();
    Box::new(g)
}

fn options(dir: &Path, clock: Clock) -> ArenaOptions {
    ArenaOptions {
        tick_ms: 40,
        clock,
        directory: dir.to_path_buf(),
        profiles: [
            ("a".to_string(), json!({"family": "toy"})),
            ("b".to_string(), json!({"family": "toy"})),
        ]
        .into_iter()
        .collect(),
        ready_timeout: Duration::from_secs(5),
        static_every_tick: true,
        bind: "127.0.0.1:0".into(),
        worker: None,
        worker_participants: None,
        worker_dir: None,
        engine_options: json!({}),
    }
}

#[test]
fn toy_mechanic_runs_in_process() {
    let dir = std::env::temp_dir().join(format!("dats-guess-{}", std::process::id()));
    let opts = options(&dir, Clock::Logical { timeout_ms: 0 });
    let (timings, report, game) = arena::run_local(guess(), Some(&dir), &opts, &|name, _| {
        Some(json!(if name == "a" { 3 } else { 7 }))
    })
    .unwrap();
    assert_eq!(timings.len(), 20);
    assert_eq!(game.scores()["a"], 10);
    assert_eq!(game.scores()["b"], 10);
    assert_eq!(report.unwrap()["scores"]["a"], json!(10));
}

#[test]
fn toy_mechanic_runs_over_http_with_logical_ticks() {
    let dir = std::env::temp_dir().join(format!("dats-guess-http-{}", std::process::id()));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let opts = options(&dir, Clock::Logical { timeout_ms: 2000 });
        let server = tokio::spawn(arena::serve(guess(), opts));
        // Wait for tokens.json, then play both participants over HTTP.
        let tokens_path = dir.join("tokens.json");
        for _ in 0..100 {
            if tokens_path.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let tokens: Value = serde_json::from_slice(&std::fs::read(&tokens_path).unwrap()).unwrap();
        let url = tokens["url"].as_str().unwrap().to_string();
        let mut players = Vec::new();
        for name in ["a", "b"] {
            let token = tokens["tokens"][name].as_str().unwrap().to_string();
            let url = url.clone();
            players.push(tokio::task::spawn_blocking(move || {
                let agent = ureq::agent();
                let mut after = -1i64;
                let mut accepted = 0;
                loop {
                    let msg: Value = agent
                        .get(&format!("{url}/arena"))
                        .query("after", &after.to_string())
                        .set("Authorization", &format!("Bearer {token}"))
                        .call()
                        .unwrap()
                        .into_json()
                        .unwrap();
                    if after >= 0 {
                        assert_eq!(msg["last"]["tick"], json!(after));
                        assert_eq!(msg["last"]["accepted"], json!(true));
                    }
                    if msg["finished"] == json!(true) {
                        return accepted;
                    }
                    after = msg["tick"].as_i64().unwrap();
                    let guess = if name == "a" { 7 } else { 3 };
                    if agent
                        .post(&format!("{url}/move"))
                        .set("Authorization", &format!("Bearer {token}"))
                        .send_json(json!({"tick": after, "action": guess}))
                        .is_ok()
                    {
                        accepted += 1;
                    }
                    // A duplicate must be rejected.
                    let dup = agent
                        .post(&format!("{url}/move"))
                        .set("Authorization", &format!("Bearer {token}"))
                        .send_json(json!({"tick": after, "action": guess}));
                    assert!(matches!(dup, Err(ureq::Error::Status(409, _))));
                }
            }));
        }
        let result = server.await.unwrap().unwrap();
        for p in players {
            assert_eq!(p.await.unwrap(), 20);
        }
        assert_eq!(result.report.unwrap()["scores"], json!({"a": 10, "b": 10}));
    });
}
