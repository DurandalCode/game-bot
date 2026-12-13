//! The loopback live-match contract used by `game-bot live-match`.
//!
//! `GET /arena?after=N` long-polls until a tick newer than N is open and returns
//! `{match_id, tick, state, remaining_ms, last, finished, eliminated}`.
//! `POST /move {tick, action}` returns 200 `{accepted, tick}` or 409 `{error}` with
//! `late`, `future`, `duplicate`, `illegal` or `malformed`.

use super::{
    config::field, datsescape, Contract, HttpConfig, LastMove, Observation, ObserveError,
    Reconciled, Submit,
};
use crate::http::{Endpoint, HttpError, Response};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

pub struct LiveContract {
    #[cfg(feature = "keep-https")]
    pool: ureq::Agent,
    transport: Transport,
    config: HttpConfig,
    kind: &'static str,
    authorization: Option<String>,
    last_request_started: Cell<Option<Instant>>,
    retry_after: Cell<Option<Instant>>,
    // Round, tick, and earliest planned poll. Never used as the send deadline.
    last_observed: Option<(String, i64, Instant)>,
    raw: Option<RefCell<RawLog>>,
}

struct RawLog {
    file: File,
    secrets: Vec<String>,
}

// Four starts spaced this far apart cannot fall in the same one-second window.
const DATSESCAPE_REQUEST_SPACING: Duration = Duration::from_millis(350);

fn next_poll(
    deadline: Instant,
    received: Instant,
    request_start: Option<Instant>,
    advance: bool,
) -> Instant {
    if !advance {
        return deadline;
    }
    let elapsed = request_start.map_or(Duration::ZERO, |t| received.saturating_duration_since(t));
    let lead = (elapsed / 2).min(Duration::from_millis(200));
    deadline.checked_sub(lead).unwrap_or(received).max(received)
}

enum Transport {
    Local(Endpoint),
    Https(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_lead_is_bounded_and_never_extends_a_timeout() {
        let start = Instant::now();
        for (elapsed, lead) in [(0, 0), (80, 40), (350, 175), (400, 200), (1500, 200)] {
            let received = start + Duration::from_millis(elapsed);
            let deadline = received + Duration::from_millis(800);
            assert_eq!(next_poll(deadline, received, Some(start), false), deadline);
            assert_eq!(next_poll(deadline, received, None, true), deadline);
            assert_eq!(next_poll(deadline, received, Some(start), true),
                       deadline - Duration::from_millis(lead));
            assert_eq!(next_poll(received, received, Some(start), true), received);
        }
    }

    #[test]
    fn early_poll_keeps_send_deadline_and_discards_duplicate_across_rounds() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let stub = std::thread::spawn(move || {
            let repeated = if cfg!(feature = "early-observe") { 1.57 } else { 0.01 };
            for (round, tick, seconds) in [("a", 9, 0.1), ("a", 9, repeated), ("a", 10, 0.1), ("b", 1, 0.7)] {
                let (mut socket, _) = server.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut lines = BufReader::new(&socket).lines();
                assert_eq!(lines.next().unwrap().unwrap(), "GET /api/arena HTTP/1.1");
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
                let body = json!({"roundId":round, "turnNo":tick, "nextTurnIn":seconds}).to_string();
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let config = serde_json::from_str(include_str!("../../../examples/datsescape-contract.json")).unwrap();
        let mut client = LiveContract::configured(
            "datsescape", &base, None, HttpConfig::from_value(&config, true).unwrap(),
        ).unwrap();
        let first = client.observe(-1, Duration::from_secs(5)).unwrap();
        let poll = client.last_observed.as_ref().unwrap().2;
        assert_eq!(first.tick, 9);
        if cfg!(feature = "early-observe") {
            assert!(poll < first.deadline);
            assert!(first.deadline.duration_since(poll) <= Duration::from_millis(200));
        } else {
            assert_eq!(poll, first.deadline);
        }
        let start = client.last_request_started.get().unwrap();
        let next = client.observe(9, Duration::from_secs(5)).unwrap();
        assert_eq!(next.tick, 10);
        assert!(start.elapsed() < Duration::from_millis(1500));
        let next = client.observe(10, Duration::from_secs(5)).unwrap();
        assert_eq!(next.round_id, "b");
        assert_eq!(next.tick, 1);
        assert!(client.last_request_started.get().unwrap().duration_since(start)
                >= DATSESCAPE_REQUEST_SPACING * 2);
        stub.join().unwrap();
    }

    #[test]
    fn rate_limit_waits_for_one_new_observation_without_replaying_move() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let stub = std::thread::spawn(move || {
            let mut first = None;
            for (method, status) in [("POST", 429), ("GET", 200)] {
                let (mut socket, _) = server.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut lines = BufReader::new(&socket).lines();
                assert!(lines.next().unwrap().unwrap().starts_with(method));
                for line in lines {
                    if line.unwrap().is_empty() { break; }
                }
                if let Some(t) = first {
                    assert!(Instant::now().duration_since(t) >= Duration::from_secs(1));
                }
                let body = json!({"roundId":"a","turnNo":11,"nextTurnIn":1.2}).to_string();
                first = Some(Instant::now());
                write!(socket, "HTTP/1.1 {status} Case\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let config = serde_json::from_str(include_str!("../../../examples/datsescape-contract.json")).unwrap();
        let mut client = LiveContract::configured(
            "datsescape", &base, None, HttpConfig::from_value(&config, true).unwrap(),
        ).unwrap();
        let budget = Duration::from_secs(3);
        assert_eq!(client.request("POST", "/api/move", None, budget).unwrap().status, 429);
        assert!(client.retry_after.get().is_some());
        assert!(matches!(client.request("GET", "/api/arena", None, Duration::from_millis(100)), Err(HttpError::NotSent(_))));
        assert!(client.retry_after.get().is_some());
        assert_eq!(client.observe(10, budget).unwrap().tick, 11);
        assert!(client.retry_after.get().is_none());
        stub.join().unwrap();
    }

    #[test]
    fn reconciles_only_explicitly_accepted_matching_commands() {
        let client = || LiveContract::new("http://127.0.0.1:8000", None).unwrap();
        let mut observation = Observation {
            round_id: "round".into(),
            tick: 5,
            state: Value::Null,
            finished: false,
            deadline: Instant::now(),
            last: None,
        };
        for (accepted, action, expected) in [
            (Some(true), "x+", Reconciled::Accepted),
            (Some(false), "x+", Reconciled::NotAccepted),
            (Some(true), "y-", Reconciled::NotAccepted),
            (None, "x+", Reconciled::AdvancedUnknown),
        ] {
            observation.last =
                client().last_move(&json!({"tick": 4, "action": action, "accepted": accepted}));
            assert_eq!(client().reconcile(4, "x+", Some(&observation)), expected);
        }
        assert_eq!(
            client().reconcile(3, "x+", Some(&observation)),
            Reconciled::AdvancedUnknown
        );
    }

    #[test]
    fn datsescape_encodes_actions_for_the_observed_round_and_turn() {
        let config =
            serde_json::from_str(include_str!("../../../examples/datsescape-contract.json"))
                .unwrap();
        let client = LiveContract::configured(
            "datsescape",
            "https://games-test.datsteam.dev",
            None,
            HttpConfig::from_value(&config, true).unwrap(),
        )
        .unwrap();
        let state = json!({
            "roundId": "7-3f9a1c", "turnNo": 125, "nextTurnIn": 0.6,
            "mice": [{"id": "mouse-1", "position": [10, 7]}]
        });
        let received = Instant::now();
        let observation = client
            .read_observation(
                Response {
                    status: 200,
                    headers: String::new(),
                    body: serde_json::to_vec(&state).unwrap(),
                },
                received,
            )
            .unwrap();
        assert_eq!(observation.state, state);
        assert_eq!(observation.deadline - received, Duration::from_millis(600));
        let body = client
            .command_body(
                &observation,
                r#"{"mice":[{"id":"mouse-1","path":[[11,7]]}]}"#,
            )
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({
                "roundId": "7-3f9a1c", "turnNo": 125,
                "mice": [{"id": "mouse-1", "path": [[11, 7]]}]
            })
        );
        assert!(client
            .command_body(&observation, r#"{"turnNo":126}"#)
            .is_err());
        let recall = client
            .command_body(&observation, r#"{"recall":true}"#)
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&recall).unwrap(),
            json!({
                "roundId": "7-3f9a1c", "turnNo": 125, "recall": true
            })
        );
    }
}

impl LiveContract {
    pub fn new(url: &str, token: Option<String>) -> Result<Self, String> {
        Self::configured("live", url, token, HttpConfig::from_file(None, false)?)
    }

    pub(crate) fn configured(
        kind: &'static str,
        url: &str,
        token: Option<String>,
        config: HttpConfig,
    ) -> Result<Self, String> {
        if token
            .as_deref()
            .is_some_and(|token| token.bytes().any(|c| c.is_ascii_control()))
        {
            return Err("invalid control character in API token".into());
        }
        let transport = if let Some(authority) = url.strip_prefix("https://") {
            if authority.split('/').next().is_none_or(str::is_empty)
                || url.bytes().any(|c| !c.is_ascii_graphic())
                || url.contains(['@', '?', '#', '\\'])
            {
                return Err("invalid HTTPS arena URL".into());
            }
            Transport::Https(url.to_owned())
        } else {
            Transport::Local(Endpoint::parse(url)?)
        };
        let authorization = token.map(|token| format!("{}{token}", config.auth_prefix));
        Ok(Self {
            #[cfg(feature = "keep-https")]
            pool: super::pooled::client(),
            transport,
            config,
            kind,
            authorization,
            last_request_started: Cell::new(None),
            retry_after: Cell::new(None),
            last_observed: None,
            raw: None,
        })
    }

    /// One request plus its raw record. The record is written for failures too.
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Response, HttpError> {
        let sent_at = crate::store::now_seconds();
        let started = Instant::now();
        let result = self.exchange(method, path, body, timeout);
        // Only a new arena observation can open another turn. No retry of
        // the failed move. Extend the existing wait instead of stacking sleeps.
        if self.kind == "datsescape" && matches!(&result, Ok(r) if r.status == 429) {
            self.retry_after.set(Some(Instant::now() + Duration::from_secs(1)));
        }
        if let Some(raw) = &self.raw {
            let (status, headers, response, error) = match &result {
                Ok(reply) => (
                    json!(reply.status),
                    json!(reply.headers),
                    json!(String::from_utf8_lossy(&reply.body)),
                    Value::Null,
                ),
                Err(error) => (Value::Null, Value::Null, Value::Null, json!(error.to_string())),
            };
            let mut raw = raw.borrow_mut();
            // `elapsed_ms` includes the wait for the rate limit.
            let record = json!({
                "ts": sent_at, "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
                "method": method, "path": path,
                "request": body.map(String::from_utf8_lossy),
                "status": status, "response_headers": headers, "response": response, "error": error,
            });
            let mut line = crate::store::clean(record, &raw.secrets).to_string();
            line.push('\n');
            if let Err(error) = raw.file.write_all(line.as_bytes()) {
                eprintln!("raw log write failed: {error}");
            }
        }
        result
    }

    fn exchange(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Response, HttpError> {
        let timeout = if self.kind == "datsescape" {
            let started = Instant::now();
            let delay = self
                .last_request_started
                .get()
                .map_or(Duration::ZERO, |last| {
                    DATSESCAPE_REQUEST_SPACING.saturating_sub(started.duration_since(last))
                });
            let delay = self.retry_after.get().map_or(delay, |t| {
                delay.max(t.saturating_duration_since(started))
            });
            if delay >= timeout {
                return Err(HttpError::NotSent(
                    "request window closed before rate limit cleared".into(),
                ));
            }
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(HttpError::NotSent("request window closed".into()));
            }
            self.retry_after.set(None);
            self.last_request_started.set(Some(Instant::now()));
            remaining
        } else {
            timeout
        };
        let header = self
            .authorization
            .as_deref()
            .map(|value| (self.config.auth_header.as_str(), value));
        let headers = header.as_slice();
        match &self.transport {
            Transport::Local(endpoint) => endpoint.request(method, path, headers, body, timeout),
            Transport::Https(base) => {
                #[cfg(feature = "keep-https")]
                if self.kind == "datsescape" && base == "https://games.datsteam.dev" {
                    return super::pooled::request(
                        &self.pool, method, &format!("{base}{path}"), headers, body, timeout,
                    );
                }
                datsescape::request(base, method, path, headers, body, timeout)
            }
        }
    }

    fn command_body(&self, observation: &Observation, action: &str) -> Result<Vec<u8>, String> {
        let command = &self.config.command;
        let mut props = command["body"].as_object().unwrap().clone();
        if let Some(key) = command["round"].as_str() {
            props.insert(key.to_owned(), observation.round_id.clone().into());
        }
        if let Some(key) = command["tick"].as_str() {
            props.insert(key.to_owned(), observation.tick.into());
        }
        let action = if self.config.action_json {
            serde_json::from_str(action).map_err(|_| "policy action is not valid JSON")?
        } else {
            Value::String(action.to_owned())
        };
        if command["flatten_action"] == true {
            let Value::Object(action) = action else {
                return Err("policy action must be a JSON object".into());
            };
            for (key, value) in action {
                if props.insert(key, value).is_some() {
                    return Err("policy action overwrites a command field".into());
                }
            }
        } else {
            props.insert(command["action"].as_str().unwrap().to_owned(), action);
        }
        serde_json::to_vec(&props).map_err(|error| error.to_string())
    }

    fn last_move(&self, value: &Value) -> Option<LastMove> {
        let fields = &self.config.last;
        let action = field(value, fields, "action");
        Some(LastMove {
            tick: field(value, fields, "tick").as_i64()?,
            action: if self.config.action_json {
                if action.is_null() {
                    return None;
                }
                action.to_string()
            } else {
                action.as_str()?.to_owned()
            },
            outcome: field(value, fields, "outcome").clone(),
            accepted: field(value, fields, "accepted").as_bool(),
        })
    }

    fn read_observation(
        &self,
        response: Response,
        received: Instant,
    ) -> Result<Observation, ObserveError> {
        if response.status != self.config.observe_status {
            return Err(ObserveError::Protocol(format!("HTTP {}", response.status)));
        }
        let raw: Value = serde_json::from_slice(&response.body)
            .map_err(|error| ObserveError::Protocol(error.to_string()))?;
        let mapping = &self.config.observation;
        let get = |key| field(&raw, mapping, key);
        let tick = get("tick")
            .as_i64()
            .ok_or_else(|| ObserveError::Protocol("missing tick".into()))?;
        let remaining =
            get("remaining").as_f64().unwrap_or(0.0).max(0.0) * self.config.deadline_unit_ms;
        let deadline = Duration::try_from_secs_f64(remaining / 1000.0)
            .ok()
            .and_then(|duration| received.checked_add(duration))
            .ok_or_else(|| ObserveError::Protocol("invalid turn deadline".into()))?;
        let round_id = match get("round") {
            Value::String(id) if !id.is_empty() => id.clone(),
            Value::Number(id) if self.config.command["round"].is_null() => id.to_string(),
            _ if !self.config.command["round"].is_null() => {
                return Err(ObserveError::Protocol("missing string round ID".into()));
            }
            _ => "round".into(),
        };
        Ok(Observation {
            round_id,
            tick,
            state: get("state").clone(),
            deadline,
            finished: get("finished").as_bool().unwrap_or(false)
                || get("eliminated").as_bool().unwrap_or(false)
                || get("end_tick").as_i64().is_some_and(|end| tick >= end),
            last: self.last_move(get("last")),
        })
    }
}

impl Contract for LiveContract {
    fn name(&self) -> &'static str {
        self.kind
    }

    fn record_raw(&mut self, path: &Path, secrets: Vec<String>) -> std::io::Result<()> {
        let file = crate::store::open_append(path)?;
        self.raw = Some(RefCell::new(RawLog { file, secrets }));
        Ok(())
    }

    fn observe(&mut self, after: i64, wait: Duration) -> Result<Observation, ObserveError> {
        let mut path = self.config.observe_path.clone();
        if let Some(query) = &self.config.after_query {
            let separator = if path.contains('?') { '&' } else { '?' };
            path.push_str(&format!("{separator}{query}={after}"));
        }
        let until = Instant::now()
            .checked_add(wait)
            .ok_or_else(|| ObserveError::Protocol("invalid observe timeout".into()))?;
        loop {
            if self.kind == "datsescape" && self.config.after_query.is_none() {
                if let Some((_, tick, poll_at)) = &self.last_observed {
                    if *tick == after {
                        let now = Instant::now();
                        std::thread::sleep(
                            poll_at
                                .saturating_duration_since(now)
                                .min(until.saturating_duration_since(now)),
                        );
                    }
                }
            }
            let response = self
                .request(
                    &self.config.observe_method,
                    &path,
                    None,
                    until.saturating_duration_since(Instant::now()),
                )
                .map_err(|error| ObserveError::Transport(error.to_string()))?;
            let received = Instant::now();
            let observation = self.read_observation(response, received)?;
            let round_changed = self
                .last_observed
                .as_ref()
                .is_some_and(|(round, _, _)| round != &observation.round_id);
            // The server can return the previous tick with nextTurnIn already
            // reset to the following turn. Re-read through the 350ms gate.
            let duplicate = cfg!(feature = "early-observe")
                && self.kind == "datsescape"
                && !round_changed
                && observation.tick == after;
            let advance = cfg!(feature = "early-observe")
                && self.kind == "datsescape"
                && self.config.after_query.is_none()
                && (observation.tick > after || round_changed);
            self.last_observed = Some((
                observation.round_id.clone(),
                observation.tick,
                if duplicate {
                    received
                } else {
                    next_poll(observation.deadline, received, self.last_request_started.get(), advance)
                },
            ));
            if self.config.after_query.is_some()
                || observation.finished
                || observation.tick > after
                || round_changed
            {
                return Ok(observation);
            }
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ObserveError::Transport(
                    "next tick was not published before the timeout".into(),
                ));
            }
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
    }

    fn submit(&mut self, observation: &Observation, action: &str, timeout: Duration) -> Submit {
        let body = match self.command_body(observation, action) {
            Ok(body) => body,
            Err(error) => return Submit::NotSent { error },
        };
        match self.request(
            &self.config.submit_method,
            &self.config.submit_path,
            Some(&body),
            timeout,
        ) {
            Err(HttpError::NotSent(error)) => Submit::NotSent { error },
            Err(HttpError::NoReply(error)) => Submit::Unknown { error },
            Ok(response) => {
                let reply: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
                let mapping = &self.config.reply;
                let marker = mapping["accepted"].as_str().is_none_or(|pointer| {
                    reply.pointer(pointer) == Some(&self.config.accepted_value)
                });
                let tick = mapping["tick"].is_null()
                    || field(&reply, mapping, "tick").as_i64() == Some(observation.tick);
                let no_errors = mapping["errors"].as_str().is_none_or(|pointer| {
                    reply
                        .pointer(pointer)
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty)
                });
                let reported_errors = field(&reply, mapping, "errors")
                    .as_array()
                    .is_some_and(|errors| !errors.is_empty());
                if response.status == self.config.accepted_status && marker && tick && no_errors {
                    Submit::Accepted {
                        outcome: Some(field(&reply, mapping, "outcome").clone())
                            .filter(|value| !value.is_null()),
                    }
                } else {
                    let reason = field(&reply, mapping, "error")
                        .as_str()
                        .or_else(|| {
                            field(&reply, mapping, "errors")
                                .as_array()?
                                .first()?
                                .as_str()
                        })
                        .unwrap_or("rejected")
                        .to_string();
                    let consumed = self
                        .config
                        .rejection_reasons
                        .get(&reason)
                        .and_then(Value::as_bool);
                    match consumed {
                        _ if response.status == self.config.rejected_status
                            && (consumed.is_some() || reported_errors) =>
                        {
                            Submit::Rejected {
                                status: response.status,
                                reason,
                                consumed,
                            }
                        }
                        _ => Submit::Unknown {
                            error: format!("HTTP {}: {reason}", response.status),
                        },
                    }
                }
            }
        }
    }

    fn reconcile(&mut self, tick: i64, action: &str, next: Option<&Observation>) -> Reconciled {
        if let Some(last) = next
            .and_then(|observation| observation.last.as_ref())
            .filter(|last| last.tick == tick)
        {
            let matches = if self.config.action_json {
                serde_json::from_str::<Value>(action)
                    .is_ok_and(|value| value.to_string() == last.action)
            } else {
                last.action == action
            };
            match last.accepted {
                Some(true) if matches => return Reconciled::Accepted,
                Some(_) => return Reconciled::NotAccepted,
                None => {} // Legacy arena: the fallback may have used the same action.
            }
        }
        match next {
            Some(observation) if observation.tick > tick || observation.finished => {
                Reconciled::AdvancedUnknown
            }
            _ => Reconciled::Open,
        }
    }
}
