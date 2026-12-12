//! Local control interface for the Python MCP server and analysts.
//!
//! HTTP/1.1 with JSON bodies on 127.0.0.1, one request per connection. Every request carries
//! `X-Control-Token` from `<id>.control.json`. See `docs/rust-harness.md` for the full contract.

use crate::core::{Core, ReplaceError};
use crate::http::{read_request, write_json, ServerRequest};
use crate::store;
use serde_json::{json, Value};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn spawn(core: Arc<Core>, listener: TcpListener) {
    std::thread::Builder::new().name("control".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let core = core.clone();
            // Long-polls (review/next) must not block status calls, so each connection gets a thread.
            let _ = std::thread::Builder::new().name("control-conn".into()).spawn(move || handle(&core, stream));
        }
    }).expect("control thread");
}

fn handle(core: &Core, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = match read_request(&stream) {
        Ok(request) => request,
        Err(error) => {
            let _ = write_json(&stream, 400, &json!({"error": error.to_string()}));
            return;
        }
    };
    if request.header("x-control-token") != Some(core.control_token.as_str()) {
        let _ = write_json(&stream, 401, &json!({"error": "unauthorized"}));
        return;
    }
    let (status, body) = route(core, &request);
    let _ = write_json(&stream, status, &body);
}

fn body(request: &ServerRequest) -> Result<Value, (u16, Value)> {
    serde_json::from_slice(&request.body).map_err(|error| (400, json!({"error": format!("invalid JSON: {error}")})))
}

fn limit(request: &ServerRequest, default: usize, max: usize) -> usize {
    request.param("limit").and_then(|v| v.parse().ok()).unwrap_or(default).clamp(1, max)
}

fn replace_reply(core: &Core, result: Result<store::Revision, ReplaceError>) -> (u16, Value) {
    match result {
        Ok(revision) => (200, json!({"strategy_revision": revision.number, "strategy": revision.strategy})),
        Err(ReplaceError::Stale(current)) => (409, json!({
            "error": "stale_revision", "current_revision": current,
            "message": "Strategy revision is stale.",
        })),
        Err(ReplaceError::Invalid(message)) => (422, json!({"error": "invalid_strategy", "message": message})),
        Err(ReplaceError::Io(message)) => {
            core.log("control_error", json!({"error": message}));
            (500, json!({"error": "storage", "message": message}))
        }
    }
}

fn active(core: &Core) -> Result<(), (u16, Value)> {
    let status = core.shared().status.clone();
    if status == "running" || status == "paused" {
        Ok(())
    } else {
        Err((409, json!({"error": "inactive", "message": format!("Match {} is {status}.", core.match_id)})))
    }
}

fn route(core: &Core, request: &ServerRequest) -> (u16, Value) {
    let result = (|| -> Result<(u16, Value), (u16, Value)> {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/status") => Ok((200, core.status())),
            ("GET", "/events") => {
                let events = store::tail_events(core.journal().path(), limit(request, 3, 1000))
                    .map_err(|e| (500, json!({"error": e.to_string()})))?;
                Ok((200, json!(events)))
            }
            ("GET", "/history") => Ok((200, json!(core.revisions().history(limit(request, 20, 1000))))),
            ("POST", "/pause") => {
                active(core)?;
                {
                    let mut shared = core.shared();
                    if shared.status == "running" {
                        shared.paused = true;
                        shared.status = "paused".into();
                    }
                }
                core.signal.notify_all();
                core.log("control", json!({"command": "pause"}));
                Ok((200, core.status()))
            }
            ("POST", "/resume") => {
                active(core)?;
                {
                    let mut shared = core.shared();
                    if shared.status == "paused" {
                        shared.paused = false;
                        shared.status = "running".into();
                    }
                }
                core.signal.notify_all();
                core.log("control", json!({"command": "resume"}));
                Ok((200, core.status()))
            }
            ("POST", "/stop") => {
                active(core)?;
                {
                    let mut shared = core.shared();
                    shared.stop = true;
                    shared.status = "stopping".into();
                }
                core.signal.notify_all();
                core.log("control", json!({"command": "stop"}));
                Ok((200, core.status()))
            }
            ("POST", "/strategy") => {
                active(core)?;
                let input = body(request)?;
                let expected = input["expected_revision"].as_u64().ok_or((422, json!({"error": "expected_revision is required"})))?;
                let reason = input["reason"].as_str().unwrap_or("operator");
                let source = input["source"].as_str().unwrap_or("operator");
                Ok(replace_reply(core, core.replace(expected, &input["strategy"], source, reason)))
            }
            ("POST", "/rollback") => {
                active(core)?;
                let input = body(request)?;
                let expected = input["expected_revision"].as_u64().ok_or((422, json!({"error": "expected_revision is required"})))?;
                let target = input["target_revision"].as_u64().ok_or((422, json!({"error": "target_revision is required"})))?;
                if target >= expected {
                    return Err((422, json!({"error": "invalid_target", "message": "Rollback must target an earlier revision."})));
                }
                let strategy = core.revisions().get(target)
                    .ok_or((422, json!({"error": "unknown_revision", "message": format!("Unknown strategy revision {target}")})))?
                    .strategy;
                Ok(replace_reply(core, core.replace(expected, &strategy, "operator", &format!("Restored revision {target}."))))
            }
            ("POST", "/review/request") => {
                active(core)?;
                let mut shared = core.shared();
                let queued = shared.analyst_enabled && shared.pending.is_none() && !shared.review_requested;
                if queued {
                    shared.review_requested = true;
                }
                Ok((200, json!({"queued": queued, "analyst_enabled": shared.analyst_enabled})))
            }
            ("GET", "/review/next") => {
                // Long-poll for the analyst bridge: returns a case not yet handed out, or 204.
                let wait = Duration::from_millis(request.param("wait_ms").and_then(|v| v.parse().ok()).unwrap_or(0).min(25_000));
                let deadline = Instant::now() + wait;
                let mut shared = core.shared();
                loop {
                    if let Some(pending) = shared.pending.as_mut().filter(|p| !p.handed_out) {
                        pending.handed_out = true;
                        return Ok((200, json!({"review_id": pending.id, "case": pending.case})));
                    }
                    let now = Instant::now();
                    if now >= deadline || matches!(shared.status.as_str(), "finished" | "stopped" | "failed") {
                        return Ok((204, Value::Null));
                    }
                    shared = core.signal.wait_timeout(shared, deadline - now)
                        .map(|(g, _)| g).unwrap_or_else(|p| p.into_inner().0);
                }
            }
            ("POST", "/review/result") => {
                let input = body(request)?;
                let id = input["review_id"].as_u64().ok_or((422, json!({"error": "review_id is required"})))?;
                let mut shared = core.shared();
                if !shared.pending.as_ref().is_some_and(|p| p.id == id) {
                    return Ok((409, json!({"error": "unknown_review", "message": "No pending review with this id."})));
                }
                shared.review_results.push_back(input);
                Ok((200, json!({"queued": true, "applies": "next turn boundary"})))
            }
            _ => Err((404, json!({"error": "unknown endpoint"}))),
        }
    })();
    result.unwrap_or_else(|error| error)
}
