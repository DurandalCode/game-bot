use crate::live::plan;
use crate::numeric::{NumericEvidence, DEFAULTS, RULES};
use crate::selector::Selector;
use crate::strategy::MetaStrategy;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::{Duration, Instant};

struct Loopback {
    address: SocketAddrV4,
    token: String,
}

impl Loopback {
    fn new(url: &str, token: String) -> io::Result<Self> {
        let port = url.strip_prefix("http://127.0.0.1:").and_then(|port| port.parse::<u16>().ok())
            .filter(|&port| port != 0).ok_or_else(|| io::Error::other("Expected a loopback match URL."))?;
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) {
            return Err(io::Error::other("Invalid local bot token."));
        }
        Ok(Self { address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), token })
    }

    fn request(&self, method: &str, path: &str, body: &[u8]) -> io::Result<(u16, Value)> {
        let timeout = Duration::from_secs(3);
        let mut connection = TcpStream::connect_timeout(&self.address.into(), timeout)?;
        connection.set_read_timeout(Some(if method == "GET" { Duration::from_secs(30) } else { timeout }))?;
        connection.set_write_timeout(Some(timeout))?;
        write!(
            connection,
            concat!(
                "{} {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n",
                "Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            ),
            method, path, self.address, self.token, body.len(),
        )?;
        connection.write_all(body)?;
        let mut response = Vec::new();
        connection.take(512 * 1024).read_to_end(&mut response)?;
        let boundary = response.windows(4).position(|bytes| bytes == b"\r\n\r\n")
            .ok_or_else(|| io::Error::other("Incomplete local API response."))?;
        let header = std::str::from_utf8(&response[..boundary]).map_err(io::Error::other)?;
        let status = header.split_whitespace().nth(1).and_then(|value| value.parse::<u16>().ok())
            .ok_or_else(|| io::Error::other("Missing local API response status."))?;
        let payload = match serde_json::from_slice(&response[boundary + 4..]) {
            Ok(payload) => payload,
            Err(error) if status == 200 => return Err(io::Error::other(error)),
            Err(_) => Value::Null,
        };
        Ok((status, payload))
    }
}

fn advertised(state: &Value, config: &Value) -> [i64; RULES.len()] {
    std::array::from_fn(|index| {
        config["rule_estimates"].as_array().into_iter().flatten()
            .find(|estimate| estimate["rule"] == RULES[index])
            .and_then(|estimate| estimate["value"].as_i64())
            .or_else(|| state["public_rules"][RULES[index]].as_i64())
            .unwrap_or(DEFAULTS[index])
    })
}

fn observed_outcome(tick: u64, state: &Value, last: &Value) -> Value {
    let outcome = &last["outcome"];
    let food_kind = if outcome["reward"].as_i64().unwrap_or(0) > 0 {
        state["food"].as_array().into_iter().flatten()
            .find(|food| food["position"] == outcome["head"])
            .map(|food| food["kind"].clone()).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    json!({
        "tick": tick, "action": last["action"],
        "observation": {"head": state["body"][0], "points": state["points"], "food_kind": food_kind},
        "outcome": outcome,
    })
}

fn with_estimates(mut config: Value, learned: Vec<Value>) -> Value {
    let estimates = config["rule_estimates"].as_array_mut().expect("strategy estimates are an array");
    for estimate in learned {
        estimates.retain(|entry| entry["rule"] != estimate["rule"]);
        estimates.push(estimate);
    }
    estimates.sort_by(|left, right| left["rule"].as_str().cmp(&right["rule"].as_str()));
    config
}

pub fn run(url: &str, token: String, config: Value) -> io::Result<()> {
    let api = Loopback::new(url, token)?;
    let provider = std::env::var("GAME_BOT_META_PROVIDER").ok();
    let comparison = provider.is_some();
    let fixed = provider.as_deref() == Some("fixed");
    let mut meta = match provider.as_deref() {
        None | Some("fixed" | "rust") => MetaStrategy::new(config)?,
        Some(model) => MetaStrategy::with_model(
            config, std::env::var("GAME_BOT_META_PYTHON").map_err(io::Error::other)?, model.into(),
        )?,
    };
    let mut active = meta.config.clone();
    let baseline = meta.config.clone();
    let mut revision = 1;
    let mut revisions = Vec::new();
    let mut reviews = Vec::new();
    let mut previous: Option<(u64, Value)> = None;
    let mut selector = Selector::default();
    let mut evidence = NumericEvidence::default();
    let mut latest_numeric = [None; RULES.len()];
    let mut trace = VecDeque::new();
    let mut planning_samples = VecDeque::new();
    let mut requested = 0;
    let review_limit = if comparison { 5 } else { usize::MAX };
    let mut pending = Vec::new();
    let mut accepted = 0;
    let mut accepted_while_review_pending = 0;
    let mut deadline_skips = 0;
    let mut unconfirmed = 0;
    loop {
        let after = previous.as_ref().map(|(tick, _)| tick.to_string()).unwrap_or_else(|| "-1".into());
        let (status, mut view) = api.request("GET", &format!("/arena?after={after}"), &[])?;
        let received_at = Instant::now();
        if status != 200 {
            return Err(io::Error::other(format!("Local arena returned HTTP {status}.")));
        }
        let tick = view["tick"].as_u64().ok_or_else(|| io::Error::other("Arena response has no tick."))?;
        if let Some((prior, state)) = previous.take() {
            if view["last"]["tick"].as_u64() == Some(prior) && prior.checked_add(1) == Some(tick) {
                let observed = observed_outcome(prior, &state, &view["last"]);
                for witness in evidence.record(&observed) {
                    latest_numeric[witness.rule] = Some(witness.value);
                    let outcome = selector.record(witness, advertised(&state, &baseline)[witness.rule], &meta.selector);
                    if outcome["changed_measurement"] == true {
                        meta.record_rule_change(witness.tick);
                    }
                    pending.push(outcome);
                }
                if comparison {
                    trace.push_back(observed);
                    if trace.len() > crate::strategy::MAX_EVIDENCE {
                        trace.pop_front();
                    }
                }
            }
        }
        if view["finished"] == true || view["eliminated"] == true {
            if let Some(review) = meta.poll(tick, revision, true, &latest_numeric) {
                reviews.push(review);
            }
            println!("{}", json!({
                "accepted": accepted, "deadline_skips": deadline_skips, "unconfirmed": unconfirmed,
                "accepted_while_review_pending": accepted_while_review_pending,
                "selector": selector.status(), "strategy_revision": revision, "strategy": active,
                "strategy_updates": revisions, "meta_reviews": reviews,
            }));
            return Ok(());
        }
        let state = view["state"].take();
        let mut next = meta.config.clone();
        let learned = selector.estimates(advertised(&state, &baseline), &meta.selector);
        if !comparison {
            next = with_estimates(next, learned.clone());
        }
        // A fresh measurement can already have superseded the worker's snapshot at this boundary.
        let observed_revision = revision + u64::from(next != active);
        let review = meta.poll(tick, observed_revision, false, &latest_numeric);
        if let Some(review) = &review {
            if review["disposition"] == "applied" {
                next = meta.config.clone();
                if !comparison {
                    next = with_estimates(next, learned.clone());
                }
            }
            reviews.push(review.clone());
        }
        if next != active {
            revision += 1;
            active = next;
            revisions.push(json!({
                "tick": tick, "strategy_revision": revision, "parent_revision": revision - 1,
                "strategy": active, "review": review.filter(|review| review["disposition"] == "applied"),
                "measurements": pending,
                "selector": selector.status(),
            }));
        }
        if !fixed && requested < review_limit && meta.schedule(tick, revision, &active, || {
            if !comparison {
                return Value::Null;
            }
            let turns = active["analysis"]["evidence_window"].as_u64().unwrap() as usize;
            let mut context = json!({
                "strategy": active, "summary_id": format!("summary:{tick}"),
                "movement_trace": {"size": state["size"], "turns": trace},
                "planning_context": {"recent": planning_samples.iter().skip(planning_samples.len().saturating_sub(turns)).collect::<Vec<_>>()},
                "match_context": {
                    "points": state["points"], "scores": state["scores"],
                    "collisions": state["collisions"], "turns_remaining": state["turns_remaining"],
                },
            });
            if provider.as_deref() == Some("rust") {
                context["rust_estimates"] = with_estimates(baseline.clone(), learned)["rule_estimates"].take();
            }
            context
        }) {
            requested += 1;
        }
        let pending_review_tick = meta.pending_tick();
        if state["body"].as_array().is_some_and(|body| !body.is_empty()) {
            let remaining = view["remaining_ms"].as_f64().unwrap_or(0.0)
                - received_at.elapsed().as_secs_f64() * 1000.0;
            if remaining > 7.0 {
                let (plan_request, budget_ms) = meta.planning_input(&state, &active, remaining);
                let started = Instant::now();
                let search = plan(&plan_request).ok_or_else(|| io::Error::other("Invalid native planning state."))?;
                let planning_ms = started.elapsed().as_secs_f64() * 1000.0;
                meta.record_search(tick, &search, planning_ms, budget_ms);
                if comparison {
                    planning_samples.push_back(json!({
                        "tick": tick, "planning_ms": planning_ms, "search": search,
                    }));
                    if planning_samples.len() > crate::strategy::MAX_EVIDENCE {
                        planning_samples.pop_front();
                    }
                }
                let command = json!({
                    "tick": tick, "action": search["action"],
                    "decision": {"reason": "Rust strategy", "rule_estimates": active["rule_estimates"],
                                 "strategy_revision": revision, "strategy": active,
                                 "pending_review_tick": pending_review_tick,
                                 "selector": selector.status(), "measurements": pending,
                                 "search": search, "planning_ms": planning_ms},
                });
                let data = serde_json::to_vec(&command).map_err(io::Error::other)?;
                match api.request("POST", "/move", &data) {
                    Ok((200, response)) if response["accepted"] == true => {
                        accepted += 1;
                        accepted_while_review_pending += usize::from(pending_review_tick.is_some());
                        pending.clear();
                    }
                    // The next observation supplies the authoritative result. Never resend this POST.
                    _ => {
                        unconfirmed += 1;
                        if pending.len() > 16 {
                            pending.drain(..pending.len() - 16);
                        }
                    }
                }
            } else {
                deadline_skips += 1;
            }
        }
        if pending.len() > 16 {
            pending.drain(..pending.len() - 16);
        }
        previous = Some((tick, state));
    }
}
