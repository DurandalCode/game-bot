//! Loopback HTTP arena.
//!
//! Contract (shape after the DatsSol Swagger, semantics after our journals):
//! * `GET  /api/arena`   header `X-Auth-Token` → the player's view of the published tick. The
//!   list of own relays is named `sites` while contract = 1 and `relays` from contract = 2.
//! * `POST /api/command` header `X-Auth-Token`, body `{"tick": t, "action": "link"|"service"|
//!   "disrupt"|"hold", "at": [x, y]}` → `{"code": 0, "errors": []}`.
//!   One effective plan per tick: a second plan gets `command already submitted this turn`;
//!   a plan for another tick gets `stale tick`; game-rule problems come back in `errors` with
//!   `code: 0`, as DatsSol does. Malformed JSON or a bad token is HTTP 400 with `code != 0`.
//! * `GET /api/logs` → the server-side event lines of this player.
//!
//! Timer: `Real` opens a 600 ms window at publication, measured with `Instant` (monotonic).
//! When the window closes the tick is resolved and the next tick is published with a full
//! window, however late the resolution was. `Logical` closes a tick as soon as every player has
//! submitted (or after `logical_timeout`), for fast series over the same HTTP contract.

use crate::engine::Engine;
use crate::model::{ActionKind, Plan};
use crate::rules::CanalsRules;
use crate::scenario::Scenario;
use serde_json::{json, Value};
use std::collections::HashMap;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Real,
    Logical,
}

pub struct Shared {
    pub eng: Engine,
    pub published_at: Instant,
    pub deadline: Option<Instant>,
    pub plans: Vec<Option<Plan>>,
    pub order: Vec<usize>,
    pub open: bool,
    pub start: Instant,
    pub tokens: HashMap<String, usize>,
    pub logs: Vec<Vec<Value>>,
    pub streams: Vec<Vec<Value>>,
    pub rejections: usize,
    pub accepted_total: usize,
}

pub struct Arena {
    pub shared: Arc<(Mutex<Shared>, Condvar)>,
    pub clock: Clock,
    pub window: Duration,
}

fn obs_json(eng: &Engine, i: usize, published_at: Instant, deadline: Option<Instant>) -> Value {
    let o = eng.observe(i);
    let own: Vec<Value> = o.own.iter().map(|(p, hp)| json!({"position": [p.0, p.1], "hp": hp, "isMain": *p == o.home})).collect();
    let next = deadline.map(|d| d.saturating_duration_since(Instant::now()).as_secs_f64());
    let mut v = json!({
        "turnNo": o.tick,
        "turns": eng.scenario.turns,
        "nextTurnIn": next,
        "size": [o.size.0, o.size.1],
        "home": [o.home.0, o.home.1],
        "points": o.points,
        "charge": o.charge,
        "contract": eng.current_contract(),
        "enemy": o.enemy.iter().map(|p| json!({"position": [p.0, p.1]})).collect::<Vec<_>>(),
        "frontier": o.frontier.iter().map(|(p, k)| json!({"position": [p.0, p.1], "kind": crate::terrain::kind_str(*k)})).collect::<Vec<_>>(),
        "ledger": o.ledger,
        "publishedMsAgo": published_at.elapsed().as_secs_f64() * 1e3,
    });
    v[o.contract_field] = Value::Array(own);
    v
}

impl Arena {
    pub fn new(sc: Scenario, clock: Clock) -> (Arena, Vec<(String, String)>) {
        let rules = CanalsRules { p: sc.params.clone() };
        let eng = Engine::new(sc, Box::new(rules), if clock == Clock::Real { "fixed_window_from_publication" } else { "logical" });
        let n = eng.world.players.len();
        let mut tokens = HashMap::new();
        let mut creds = Vec::new();
        for (i, name) in eng.world.players.iter().enumerate() {
            let tok = format!("tok-{:016x}", crate::terrain::splitmix(eng.scenario.seed ^ (i as u64 + 1) * 7919));
            tokens.insert(tok.clone(), i);
            creds.push((name.clone(), tok));
        }
        let now = Instant::now();
        let window = Duration::from_millis(eng.scenario.tick_ms);
        let shared = Shared {
            eng,
            published_at: now,
            deadline: if clock == Clock::Real { Some(now + window) } else { None },
            plans: vec![None; n],
            order: Vec::new(),
            open: true,
            start: now,
            tokens,
            logs: vec![Vec::new(); n],
            streams: vec![Vec::new(); n],
            rejections: 0,
            accepted_total: 0,
        };
        (Arena { shared: Arc::new((Mutex::new(shared), Condvar::new())), clock, window }, creds)
    }

    /// Resolve ticks until the match is over. Runs on its own thread.
    pub fn tick_loop(&self, logical_timeout: Duration) {
        let (m, cv) = &*self.shared;
        {
            // tick 0 is published when the timer starts, not when the arena was built
            let mut g = m.lock().unwrap();
            let now = Instant::now();
            g.published_at = now;
            g.start = now;
            if self.clock == Clock::Real {
                g.deadline = Some(now + self.window);
            }
        }
        loop {
            let mut g = m.lock().unwrap();
            if g.eng.finished() {
                g.open = false;
                cv.notify_all();
                return;
            }
            match self.clock {
                Clock::Real => {
                    let dl = g.deadline.unwrap();
                    while Instant::now() < dl {
                        let left = dl.saturating_duration_since(Instant::now());
                        g = cv.wait_timeout(g, left).unwrap().0;
                    }
                }
                Clock::Logical => {
                    let started = Instant::now();
                    let n = g.plans.len();
                    while g.order.len() < n && started.elapsed() < logical_timeout {
                        g = cv.wait_timeout(g, Duration::from_millis(5)).unwrap().0;
                    }
                }
            }
            // close the window, resolve
            let close = Instant::now();
            let lateness = g.deadline.map(|d| close.saturating_duration_since(d).as_secs_f64() * 1e3).unwrap_or(0.0);
            let since = g.published_at.duration_since(g.start).as_secs_f64() * 1e3;
            let plans = std::mem::replace(&mut g.plans, Vec::new());
            let order = std::mem::take(&mut g.order);
            let n = plans.len();
            g.eng.step(&plans, &order, (since, lateness));
            g.plans = vec![None; n];
            // publish next tick with a full window
            let now = Instant::now();
            g.published_at = now;
            g.deadline = if self.clock == Clock::Real { Some(now + self.window) } else { None };
            cv.notify_all();
        }
    }

    pub fn handle(&self, method: &str, url: &str, token: Option<&str>, body: &str) -> (u16, Value) {
        let (m, cv) = &*self.shared;
        let mut g = m.lock().unwrap();
        let Some(&i) = token.and_then(|t| g.tokens.get(t)) else {
            return (401, json!({"code": 401, "errors": ["token required"]}));
        };
        let name = g.eng.world.players[i].clone();
        match (method, url) {
            ("GET", "/api/arena") => {
                let v = obs_json(&g.eng, i, g.published_at, g.deadline);
                (200, v)
            }
            ("GET", "/api/logs") => (200, Value::Array(g.logs[i].clone())),
            ("POST", "/api/command") => {
                let Ok(b) = serde_json::from_str::<Value>(body) else {
                    return (400, json!({"code": 400, "errors": ["malformed json"]}));
                };
                let tick = g.eng.world.tick;
                if g.eng.finished() {
                    return (200, json!({"code": 0, "errors": ["game is over"]}));
                }
                let sub = b["tick"].as_i64();
                if sub != Some(tick as i64) {
                    g.eng.log.rejection(&name, tick, sub, "stale_tick");
                    g.rejections += 1;
                    return (200, json!({"code": 0, "errors": ["stale tick"]}));
                }
                if let Some(dl) = g.deadline {
                    if Instant::now() >= dl {
                        g.eng.log.rejection(&name, tick, sub, "window_closed");
                        g.rejections += 1;
                        return (200, json!({"code": 0, "errors": ["turn window closed"]}));
                    }
                }
                if g.plans[i].is_some() {
                    g.eng.log.rejection(&name, tick, sub, "duplicate");
                    g.rejections += 1;
                    return (200, json!({"code": 0, "errors": ["command already submitted this turn"]}));
                }
                let action: Option<ActionKind> = serde_json::from_value(b["action"].clone()).ok();
                let Some(action) = action else {
                    return (200, json!({"code": 0, "errors": ["empty command: no action provided"]}));
                };
                let at = b["at"].as_array().and_then(|a| Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32)));
                let plan = Plan { action, at };
                if let Err(e) = g.eng.rules.precheck(&g.eng.world, i, &plan) {
                    g.logs[i].push(json!({"time": tick, "message": e}));
                    return (200, json!({"code": 0, "errors": [e]}));
                }
                let remaining = g.deadline.map(|d| d.saturating_duration_since(Instant::now()).as_secs_f64() * 1e3);
                let contract = g.eng.current_contract();
                g.eng.log.accept("http_accept", &name, tick, &plan, remaining, contract);
                let obs = obs_json(&g.eng, i, g.published_at, g.deadline);
                g.streams[i].push(json!({"tick": tick, "observation": obs, "plan": plan}));
                g.plans[i] = Some(plan);
                g.order.push(i);
                g.accepted_total += 1;
                cv.notify_all();
                (200, json!({"code": 0, "errors": []}))
            }
            _ => (404, json!({"code": 404, "errors": ["not found"]})),
        }
    }

    /// Serve HTTP on loopback until the match ends. Returns the bound address.
    pub fn serve(self: &Arc<Self>, port: u16, workers: usize) -> (String, Vec<std::thread::JoinHandle<()>>) {
        let server = Arc::new(tiny_http::Server::http(("127.0.0.1", port)).unwrap());
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let mut hs = Vec::new();
        for _ in 0..workers {
            let s = server.clone();
            let a = self.clone();
            hs.push(std::thread::spawn(move || loop {
                let Ok(Some(mut rq)) = s.recv_timeout(Duration::from_millis(100)) else {
                    if !a.shared.0.lock().unwrap().open { return; }
                    continue;
                };
                let token = rq.headers().iter().find(|h| h.field.equiv("X-Auth-Token")).map(|h| h.value.as_str().to_string());
                let mut body = String::new();
                let _ = rq.as_reader().read_to_string(&mut body);
                let method = rq.method().as_str().to_string();
                let url = rq.url().split('?').next().unwrap_or("").to_string();
                let (code, v) = a.handle(&method, &url, token.as_deref(), &body);
                let resp = tiny_http::Response::from_string(v.to_string())
                    .with_status_code(code)
                    .with_header(tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap());
                let _ = rq.respond(resp);
            }));
        }
        (addr, hs)
    }
}
