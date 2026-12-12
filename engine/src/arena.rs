//! Arena core: HTTP contract of `game_bot.live_match`, tick clock, journals.
//!
//! * `GET /arena?after=N` long-polls until the frame for a tick `> N` opens
//!   and returns `{match_id, tick, state, remaining_ms, last, finished, eliminated}`.
//! * `POST /move` with `{tick, action, decision?}`: one accepted command per
//!   participant per tick; `future`, `late`, `duplicate`, `illegal`,
//!   `malformed` rejections (HTTP 409) are journaled as `move_rejected`.
//! * A participant that needs to act and sent nothing keeps its previous
//!   command if legal, otherwise the mechanic's first legal command.
//!
//! Clocks: `Wall` opens tick `t` at `origin + t·period` on the monotonic
//! clock and closes it at the deadline regardless of late requests.
//! `Logical` closes a tick as soon as every participant that has to act has
//! submitted (with a safety timeout), for fast series.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::http::{HeaderMap, Method, StatusCode};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use tokio::sync::{watch, Notify};

use crate::fields;
use crate::journal::Journal;
use crate::mechanic::GameState;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clock {
    Wall,
    Logical { timeout_ms: u64 },
}

#[derive(Clone, Debug)]
pub struct ArenaOptions {
    pub tick_ms: u64,
    pub clock: Clock,
    pub directory: PathBuf,
    pub profiles: IndexMap<String, Value>,
    pub ready_timeout: Duration,
    pub static_every_tick: bool,
    pub bind: String,
    /// Worker argv template; `{url} {name} {seed} {tick_ms}` are substituted in each argument.
    pub worker: Option<Vec<String>>,
    /// Participants started by `worker` (others are external and use tokens.json).
    pub worker_participants: Option<HashSet<String>>,
    pub worker_dir: Option<PathBuf>,
    /// Mechanic options used to create the game (lets `replay` rebuild it).
    pub engine_options: Value,
}

struct Frame {
    tick: u32,
    deadline: Instant,
    views: HashMap<String, Arc<str>>,
    eliminated: HashMap<String, bool>,
    required: HashSet<String>,
    commands: IndexMap<String, Value>,
    closed: bool,
}

struct Inner {
    game: Box<dyn GameState>,
    frame: Option<Frame>,
    finished: bool,
    last: HashMap<String, Value>,
    headings: HashMap<String, Value>,
    ready: HashSet<String>,
    journal: Journal,
    arbiter: Journal,
    origin: Option<Instant>,
}

struct Shared {
    inner: Mutex<Inner>,
    updates: watch::Sender<u64>,
    all_ready: Notify,
    submitted: Notify,
    tokens: HashMap<String, String>,
    match_id: String,
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0
}

fn token() -> String {
    let mut bytes = [0u8; 24];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut bytes);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

type HttpResponse = Response<Full<Bytes>>;

fn json_response(status: StatusCode, body: String) -> HttpResponse {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .expect("fixed response headers")
}

async fn route(shared: Arc<Shared>, request: Request<Incoming>) -> HttpResponse {
    let (parts, body) = request.into_parts();
    match (parts.method, parts.uri.path()) {
        (Method::GET, "/arena") => {
            let after = form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
                .find(|(key, _)| key == "after")
                .map(|(_, value)| value.parse::<i64>());
            match after {
                Some(Err(_)) => error(400, "invalid tick"),
                Some(Ok(tick)) => observe(shared, parts.headers, tick).await,
                None => observe(shared, parts.headers, -1).await,
            }
        }
        (Method::POST, "/move") => {
            if shared.actor(&parts.headers).is_none() {
                return error(401, "unauthorized");
            }
            match Limited::new(body, 16_000).collect().await {
                Ok(data) => submit(shared, parts.headers, data.to_bytes()),
                Err(err) if err.is::<http_body_util::LengthLimitError>() => {
                    error(413, "body too large")
                }
                Err(_) => error(400, "incomplete body"),
            }
        }
        (_, "/arena" | "/move") => error(405, "method not allowed"),
        _ => error(404, "not found"),
    }
}

async fn http_connection<T>(stream: T, shared: Arc<Shared>)
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let service = service_fn(|request| {
        let shared = shared.clone();
        async move { Ok::<_, std::convert::Infallible>(route(shared, request).await) }
    });
    let _ = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

async fn listen_tcp(listener: tokio::net::TcpListener, shared: Arc<Shared>) {
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            result = listener.accept() => match result {
                Ok((stream, _)) => { connections.spawn(http_connection(stream, shared.clone())); }
                Err(error) => { eprintln!("arena accept: {error}"); break; }
            },
            _ = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

fn error(status: u16, message: &str) -> HttpResponse {
    json_response(
        StatusCode::from_u16(status).unwrap(),
        json!({ "error": message }).to_string(),
    )
}

impl Shared {
    fn actor(&self, headers: &HeaderMap) -> Option<String> {
        let value = headers.get("authorization")?.to_str().ok()?;
        self.tokens.get(value.strip_prefix("Bearer ")?).cloned()
    }

    fn bump(&self) {
        self.updates.send_modify(|v| *v += 1);
    }
}

async fn observe(shared: Arc<Shared>, headers: HeaderMap, after: i64) -> HttpResponse {
    let Some(name) = shared.actor(&headers) else {
        return error(401, "unauthorized");
    };
    let mut rx = shared.updates.subscribe();
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.ready.insert(name.clone());
        if inner.ready.len() == shared.tokens.len() {
            shared.all_ready.notify_one();
        }
    }
    loop {
        {
            let inner = shared.inner.lock().unwrap();
            let last = inner.last.get(&name).cloned().unwrap_or(Value::Null);
            if inner.finished {
                let body = json!({
                    "finished": true, "eliminated": false, "match_id": shared.match_id,
                    "tick": inner.game.tick(), "state": inner.game.observe(&name),
                    "remaining_ms": 0, "last": last,
                });
                return json_response(StatusCode::OK, body.to_string());
            }
            if let Some(frame) = &inner.frame {
                if !frame.closed && frame.tick as i64 > after {
                    let remaining = frame.deadline.saturating_duration_since(Instant::now());
                    let state = frame
                        .views
                        .get(&name)
                        .cloned()
                        .unwrap_or_else(|| Arc::from("null"));
                    let body = format!(
                        "{{\"match_id\":{},\"tick\":{},\"state\":{},\"remaining_ms\":{},\"last\":{},\"finished\":false,\"eliminated\":{}}}",
                        json!(shared.match_id),
                        frame.tick,
                        state,
                        ms(remaining),
                        last,
                        frame.eliminated.get(&name).copied().unwrap_or(false)
                    );
                    return json_response(StatusCode::OK, body);
                }
            }
        }
        if rx.changed().await.is_err() {
            return error(503, "arena stopped");
        }
    }
}

fn reject(
    shared: &Shared,
    inner: &mut Inner,
    name: &str,
    tick: Value,
    reason: &str,
) -> HttpResponse {
    let elapsed = inner
        .origin
        .map(|o| ms(Instant::now().saturating_duration_since(o)));
    let observed = inner.game.tick();
    let _ = inner.journal.event(
        "move_rejected",
        fields! {"bot" => name, "requested_tick" => tick, "observed_tick" => observed, "reason" => reason, "elapsed_ms" => elapsed},
    );
    let _ = shared;
    error(409, reason)
}

fn submit(shared: Arc<Shared>, headers: HeaderMap, raw: Bytes) -> HttpResponse {
    let Some(name) = shared.actor(&headers) else {
        return error(401, "unauthorized");
    };
    if raw.len() > 16000 {
        return error(413, "body too large");
    }
    let now = Instant::now();
    let message: Option<Value> = serde_json::from_slice(&raw).ok();
    let mut inner = shared.inner.lock().unwrap();
    let inner = &mut *inner;
    let Some(Value::Object(message)) = message else {
        return reject(&shared, inner, &name, Value::Null, "malformed");
    };
    let tick = match message.get("tick") {
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.as_i64().unwrap_or(i64::MAX),
        _ => return reject(&shared, inner, &name, Value::Null, "malformed"),
    };
    let action = message.get("action").cloned().unwrap_or(Value::Null);
    let (frame_tick, closed, deadline) = match &inner.frame {
        None => return reject(&shared, inner, &name, json!(tick), "future"),
        Some(f) => (f.tick as i64, f.closed, f.deadline),
    };
    if tick > frame_tick {
        return reject(&shared, inner, &name, json!(tick), "future");
    }
    if inner.finished || closed || tick < frame_tick || now >= deadline {
        return reject(&shared, inner, &name, json!(tick), "late");
    }
    if inner.frame.as_ref().unwrap().commands.contains_key(&name) {
        return reject(&shared, inner, &name, json!(tick), "duplicate");
    }
    if inner.game.validate_command(&name, &action).is_err()
        || !inner.frame.as_ref().unwrap().required.contains(&name)
    {
        return reject(&shared, inner, &name, json!(tick), "illegal");
    }
    let frame = inner.frame.as_mut().unwrap();
    frame.commands.insert(
        name.clone(),
        json!({
            "action": action,
            "decision": message.get("decision").cloned().unwrap_or(Value::Null),
            "remaining_ms_at_receipt": ms(deadline.saturating_duration_since(now)),
        }),
    );
    if frame
        .required
        .iter()
        .all(|r| frame.commands.contains_key(r))
    {
        shared.submitted.notify_one();
    }
    json_response(
        StatusCode::OK,
        json!({"accepted": true, "tick": tick}).to_string(),
    )
}

/// Timing of one tick on the engine side (journaled as `engine_ms`).
#[derive(Clone, Copy, Debug, Default)]
pub struct TickTiming {
    pub prepare_ms: f64,
    pub resolve_ms: f64,
}

pub struct ArenaResult {
    pub directory: PathBuf,
    pub journal: PathBuf,
    pub report: Option<Value>,
    pub timings: Vec<TickTiming>,
    pub url: String,
}

/// Prepare a tick: activate rules, snapshot the world, build all views.
fn prepare(
    inner: &mut Inner,
    static_every_tick: bool,
    tick: u32,
) -> Result<(
    Value,
    Map<String, Value>,
    HashMap<String, Arc<str>>,
    HashMap<String, bool>,
    HashSet<String>,
)> {
    if let Some(record) = inner.game.activate_rules() {
        inner.arbiter.event(
            "rule_activated",
            fields! {"tick" => tick, "change" => record},
        )?;
    }
    inner.game.mark_observed();
    let world = inner.game.snapshot(static_every_tick);
    let mut observations = Map::new();
    let mut views = HashMap::new();
    let mut eliminated = HashMap::new();
    let mut required = HashSet::new();
    for name in inner.game.participants() {
        let view = inner.game.observe(&name);
        views.insert(name.clone(), Arc::from(view.to_string()));
        observations.insert(name.clone(), view);
        eliminated.insert(name.clone(), inner.game.eliminated(&name));
        if inner.game.needs_command(&name) {
            required.insert(name);
        }
    }
    Ok((world, observations, views, eliminated, required))
}

/// Resolve a closed tick: fallback commands, transition, journal records.
fn resolve_tick(
    inner: &mut Inner,
    tick: u32,
    world: Value,
    observations: Map<String, Value>,
    commands: IndexMap<String, Value>,
    available_ms: f64,
    close_overrun_ms: f64,
    prepare_ms: f64,
) -> Result<TickTiming> {
    let mut applied = IndexMap::new();
    let mut missed = Vec::new();
    for name in inner.game.participants() {
        let action = if !inner.game.needs_command(&name) {
            inner.game.idle_command(&name)
        } else if let Some(c) = commands.get(&name) {
            c["action"].clone()
        } else {
            missed.push(name.clone());
            inner
                .game
                .fallback_command(&name, inner.headings.get(&name))
        };
        applied.insert(name, action);
    }
    let started = Instant::now();
    let resolution = inner.game.resolve(&applied)?;
    let resolve_ms = ms(started.elapsed());
    for (name, action) in &applied {
        inner.last.insert(
            name.clone(),
            json!({"tick": tick, "action": action, "outcome": resolution.outcomes[name],
                "accepted": commands.contains_key(name)}),
        );
        if inner.game.remembers(action) {
            inner.headings.insert(name.clone(), action.clone());
        }
    }
    let mut row = Map::new();
    row.insert("tick".into(), json!(tick));
    row.insert("world".into(), world);
    row.insert("observations".into(), Value::Object(observations));
    row.insert("commands".into(), json!(commands));
    row.insert("applied".into(), json!(applied));
    row.insert("missed".into(), json!(missed));
    for (k, v) in resolution.extra {
        row.insert(k, v);
    }
    row.insert("outcomes".into(), json!(resolution.outcomes));
    row.insert("available_ms".into(), json!(available_ms));
    row.insert("close_overrun_ms".into(), json!(close_overrun_ms));
    row.insert(
        "engine_ms".into(),
        json!({"prepare": prepare_ms, "resolve": resolve_ms}),
    );
    inner.journal.event("tick", row)?;
    for record in resolution.arbiter {
        inner
            .arbiter
            .event("arbiter", record.as_object().cloned().unwrap_or_default())?;
    }
    Ok(TickTiming {
        prepare_ms,
        resolve_ms,
    })
}

fn write_progress(directory: &Path, game: &dyn GameState) -> Result<()> {
    let path = directory.join("progress.json");
    let tmp = directory.join("progress.tmp");
    std::fs::write(&tmp, game.progress().to_string())?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

fn match_started_fields(
    game: &dyn GameState,
    options: &ArenaOptions,
    extra: Map<String, Value>,
) -> Map<String, Value> {
    let mut f = fields! {
        "id" => game.match_id(), "seed" => game.seed() as i64, "map" => game.map(), "turns" => game.turns(),
        "tick_ms" => options.tick_ms, "lives" => game.lives(), "rule_scenario" => game.rule_scenario(),
        "rules_shuffled" => game.rules_shuffled(), "profiles" => options.profiles,
    };
    f.insert("engine".into(), json!({"name": "dats-engine", "version": env!("CARGO_PKG_VERSION"), "mechanic": game.mechanic()}));
    f.insert(
        "clock".into(),
        json!(match options.clock {
            Clock::Wall => "wall".to_string(),
            Clock::Logical { .. } => "logical".to_string(),
        }),
    );
    f.insert("start_fingerprint".into(), json!(game.fingerprint()));
    f.insert("engine_options".into(), options.engine_options.clone());
    if !options.static_every_tick {
        f.insert("static".into(), game.static_layers());
    }
    f.extend(extra);
    f
}

fn open_journals(directory: &Path, game: &dyn GameState) -> Result<(Journal, Journal)> {
    std::fs::create_dir_all(directory)?;
    let journal = Journal::create(&directory.join("match.jsonl.gz"))?;
    let mut arbiter = Journal::create(&directory.join("arbiter.jsonl.gz"))?;
    arbiter.event(
        "arbiter_started",
        fields! {"id" => game.match_id(), "seed" => game.seed() as i64, "mechanic" => game.mechanic(),
            "start_fingerprint" => game.fingerprint(), "schedule" => game.scheduled()},
    )?;
    Ok((journal, arbiter))
}

/// Run a match over HTTP. Workers (if any) are spawned per participant with
/// `GAME_BOT_LIVE_TOKEN`; `tokens.json` lists tokens for external players.
pub async fn serve(game: Box<dyn GameState>, options: ArenaOptions) -> Result<ArenaResult> {
    let directory = options.directory.clone();
    let (journal, arbiter) = open_journals(&directory, game.as_ref())?;
    let names = game.participants();
    let tokens: HashMap<String, String> = names.iter().map(|n| (token(), n.clone())).collect();
    let match_id = game.match_id().to_string();
    let seed = game.seed();
    let (updates, _) = watch::channel(0u64);
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            game,
            frame: None,
            finished: false,
            last: HashMap::new(),
            headings: HashMap::new(),
            ready: HashSet::new(),
            journal,
            arbiter,
            origin: None,
        }),
        updates,
        all_ready: Notify::new(),
        submitted: Notify::new(),
        tokens: tokens.clone(),
        match_id: match_id.clone(),
    });
    let managed = options.worker.is_some()
        && options
            .worker_participants
            .as_ref()
            .is_none_or(|workers| names.iter().all(|n| workers.contains(n)));
    let listener = match options.bind.as_str() {
        "stdio" => None,
        "auto" => match tokio::net::TcpListener::bind("127.0.0.1:0").await {
            Ok(listener) => Some(listener),
            Err(error) if managed && error.kind() == std::io::ErrorKind::PermissionDenied => {
                eprintln!("TCP bind blocked ({error}); using HTTP over inherited worker sockets");
                None
            }
            Err(error) => return Err(error).context("bind REST arena to 127.0.0.1:0"),
        },
        bind => Some(
            tokio::net::TcpListener::bind(bind)
                .await
                .with_context(|| format!("bind REST arena to {bind}"))?,
        ),
    };
    anyhow::ensure!(
        listener.is_some() || managed,
        "stdio REST requires a managed worker for every participant"
    );
    let inherited = listener.is_none();
    let mut connections = tokio::task::JoinSet::new();
    let url = match listener {
        Some(listener) => {
            let url = format!("http://{}", listener.local_addr()?);
            connections.spawn(listen_tcp(listener, shared.clone()));
            url
        }
        None => "http+stdio://arena".into(),
    };
    let by_name: IndexMap<&String, &String> = names
        .iter()
        .map(|n| {
            (
                n,
                tokens
                    .iter()
                    .find(|(_, v)| *v == n)
                    .map(|(k, _)| k)
                    .unwrap(),
            )
        })
        .collect();
    std::fs::write(
        directory.join("tokens.json"),
        serde_json::to_string_pretty(&json!({"url": url, "tokens": by_name}))?,
    )?;
    eprintln!(
        "arena {match_id} listening on {url}; tokens in {}",
        directory.join("tokens.json").display()
    );

    let mut workers = Vec::new();
    if let Some(template) = &options.worker {
        anyhow::ensure!(!template.is_empty(), "worker command is empty");
        for name in &names {
            if options
                .worker_participants
                .as_ref()
                .is_some_and(|s| !s.contains(name))
            {
                continue;
            }
            let parts: Vec<String> = template
                .iter()
                .map(|arg| {
                    arg.replace("{url}", &url)
                        .replace("{name}", name)
                        .replace("{seed}", &seed.to_string())
                        .replace("{tick_ms}", &options.tick_ms.to_string())
                })
                .collect();
            let stderr = std::fs::File::create(directory.join(format!("{name}.stderr")))?;
            let mut cmd = tokio::process::Command::new(&parts[0]);
            cmd.args(&parts[1..])
                .env("GAME_BOT_LIVE_TOKEN", by_name[name])
                .stderr(stderr)
                .kill_on_drop(true);
            if inherited {
                use std::os::fd::OwnedFd;
                let (parent, child) = std::os::unix::net::UnixStream::pair()?;
                parent.set_nonblocking(true)?;
                let input: OwnedFd = child.try_clone()?.into();
                let output: OwnedFd = child.into();
                cmd.stdin(Stdio::from(input)).stdout(Stdio::from(output));
                let stream = tokio::net::UnixStream::from_std(parent)?;
                connections.spawn(http_connection(stream, shared.clone()));
            } else {
                cmd.stdin(Stdio::null()).stdout(Stdio::null());
            }
            if let Some(dir) = &options.worker_dir {
                cmd.current_dir(dir);
            }
            workers.push((
                name.clone(),
                cmd.spawn()
                    .with_context(|| format!("spawn worker {:?}", parts[0]))?,
            ));
        }
    }

    let played = play(shared.clone(), &options).await;
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.finished = true;
    }
    shared.bump();
    let mut codes = Map::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    for (name, mut child) in workers {
        let left = deadline.saturating_duration_since(Instant::now());
        let code = match tokio::time::timeout(left, child.wait()).await {
            Ok(Ok(status)) => status.code().map(|c| c as i64).unwrap_or(-1),
            _ => {
                let _ = child.kill().await;
                -9
            }
        };
        codes.insert(name, json!(code));
    }
    let external: Vec<String> = names
        .iter()
        .filter(|n| !codes.contains_key(*n))
        .cloned()
        .collect();
    for n in &external {
        // External players are not our processes; record them as clean exits and list them.
        codes.insert(n.clone(), json!(0));
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    connections.abort_all();
    let timings = played?;
    let (path, report) = {
        let mut inner = shared.inner.lock().unwrap();
        inner.journal.event(
            "worker_exit",
            fields! {"codes" => codes, "external" => external},
        )?;
        inner.journal.close()?;
        inner.arbiter.close()?;
        let path = inner.journal.path.clone();
        let report = inner.game.summarize(&path).ok();
        (path, report)
    };
    Ok(ArenaResult {
        directory,
        journal: path,
        report,
        timings,
        url,
    })
}

async fn play(shared: Arc<Shared>, options: &ArenaOptions) -> Result<Vec<TickTiming>> {
    let ready = tokio::time::timeout(options.ready_timeout, shared.all_ready.notified())
        .await
        .is_ok();
    let period = Duration::from_millis(options.tick_ms);
    let origin = Instant::now() + Duration::from_millis(100);
    let turns;
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.origin = Some(origin);
        let ready_list: Vec<String> = inner.ready.iter().cloned().collect();
        let fields = match_started_fields(
            inner.game.as_ref(),
            options,
            fields! {"all_ready" => ready, "ready" => ready_list},
        );
        inner.journal.event("match_started", fields)?;
        turns = inner.game.turns();
    }
    let mut timings = Vec::with_capacity(turns as usize);
    for tick in 0..turns {
        let prepared_at = Instant::now();
        let (world, observations, views, eliminated, required) = {
            let mut inner = shared.inner.lock().unwrap();
            prepare(&mut inner, options.static_every_tick, tick)?
        };
        let prepare_ms = ms(prepared_at.elapsed());
        let (opens, deadline) = match options.clock {
            Clock::Wall => {
                let opens = origin + period * tick;
                (opens, opens + period)
            }
            Clock::Logical { timeout_ms } => {
                let now = Instant::now();
                (now, now + Duration::from_millis(timeout_ms))
            }
        };
        tokio::time::sleep_until(opens.into()).await;
        let no_one_required = required.is_empty();
        {
            let mut inner = shared.inner.lock().unwrap();
            inner.frame = Some(Frame {
                tick,
                deadline,
                views,
                eliminated,
                required,
                commands: IndexMap::new(),
                closed: false,
            });
        }
        shared.bump();
        let opened = Instant::now();
        match options.clock {
            Clock::Wall => tokio::time::sleep_until(deadline.into()).await,
            Clock::Logical { .. } => {
                if !no_one_required {
                    let _ = tokio::time::timeout_at(deadline.into(), async {
                        loop {
                            let notified = shared.submitted.notified();
                            {
                                let inner = shared.inner.lock().unwrap();
                                let f = inner.frame.as_ref().unwrap();
                                if f.required.iter().all(|r| f.commands.contains_key(r)) {
                                    return;
                                }
                            }
                            notified.await;
                        }
                    })
                    .await;
                }
            }
        }
        let closed_at = Instant::now();
        let timing = {
            let mut inner = shared.inner.lock().unwrap();
            let frame = inner.frame.as_mut().unwrap();
            frame.closed = true;
            let commands = std::mem::take(&mut frame.commands);
            let available = ms(deadline.saturating_duration_since(opened));
            let overrun = match options.clock {
                Clock::Wall => {
                    let d = closed_at.saturating_duration_since(deadline).as_secs_f64()
                        - deadline.saturating_duration_since(closed_at).as_secs_f64();
                    (d * 1e6).round() / 1e3
                }
                Clock::Logical { .. } => 0.0,
            };
            let t = resolve_tick(
                &mut inner,
                tick,
                world,
                observations,
                commands,
                available,
                overrun,
                prepare_ms,
            )?;
            if tick % 20 == 19 || inner.game.finished() {
                inner.journal.flush()?;
                write_progress(&options.directory, inner.game.as_ref())?;
            }
            t
        };
        shared.bump();
        timings.push(timing);
    }
    let mut inner = shared.inner.lock().unwrap();
    let world = inner.game.snapshot(options.static_every_tick);
    let fingerprint = inner.game.fingerprint();
    let elapsed = origin.elapsed().as_secs_f64();
    inner.journal.event(
        "match_finished",
        fields! {"world" => world, "elapsed_seconds" => (elapsed * 1e6).round() / 1e6, "fingerprint" => fingerprint},
    )?;
    Ok(timings)
}

/// Fast in-process series: logical ticks, built-in Rust players, no HTTP.
pub fn run_local(
    mut game: Box<dyn GameState>,
    directory: Option<&Path>,
    options: &ArenaOptions,
    policy: &dyn Fn(&str, &Value) -> Option<Value>,
) -> Result<(Vec<TickTiming>, Option<Value>, Box<dyn GameState>)> {
    let mut journals = match directory {
        Some(d) => Some(open_journals(d, game.as_ref())?),
        None => None,
    };
    let origin = Instant::now();
    if let Some((j, _)) = journals.as_mut() {
        j.event(
            "match_started",
            match_started_fields(game.as_ref(), options, Map::new()),
        )?;
    }
    let mut headings: HashMap<String, Value> = HashMap::new();
    let mut timings = Vec::new();
    let names = game.participants();
    for tick in 0..game.turns() {
        let t0 = Instant::now();
        let activation = game.activate_rules();
        game.mark_observed();
        let with_journal = journals.is_some();
        let world = if with_journal {
            game.snapshot(options.static_every_tick)
        } else {
            Value::Null
        };
        let mut observations = Map::new();
        let mut commands = IndexMap::new();
        for name in &names {
            let view = game.observe(name);
            if game.needs_command(name) {
                if let Some(a) = policy(name, &view) {
                    commands.insert(name.clone(), json!({"action": a, "decision": Value::Null, "remaining_ms_at_receipt": 0.0}));
                }
            }
            if with_journal {
                observations.insert(name.clone(), view);
            }
        }
        let prepare_ms = ms(t0.elapsed());
        let mut applied = IndexMap::new();
        let mut missed = Vec::new();
        for name in &names {
            let action = if !game.needs_command(name) {
                game.idle_command(name)
            } else if let Some(c) = commands.get(name) {
                c["action"].clone()
            } else {
                missed.push(name.clone());
                game.fallback_command(name, headings.get(name))
            };
            applied.insert(name.clone(), action);
        }
        let t1 = Instant::now();
        let resolution = game.resolve(&applied)?;
        let resolve_ms = ms(t1.elapsed());
        for (n, a) in &applied {
            if game.remembers(a) {
                headings.insert(n.clone(), a.clone());
            }
        }
        if let Some((journal, arbiter)) = journals.as_mut() {
            if let Some(record) = activation {
                arbiter.event(
                    "rule_activated",
                    fields! {"tick" => tick, "change" => record},
                )?;
            }
            let mut row = Map::new();
            row.insert("tick".into(), json!(tick));
            row.insert("world".into(), world);
            row.insert("observations".into(), Value::Object(observations));
            row.insert("commands".into(), json!(commands));
            row.insert("applied".into(), json!(applied));
            row.insert("missed".into(), json!(missed));
            for (k, v) in resolution.extra {
                row.insert(k, v);
            }
            row.insert("outcomes".into(), json!(resolution.outcomes));
            row.insert("available_ms".into(), json!(0.0));
            row.insert("close_overrun_ms".into(), json!(0.0));
            row.insert(
                "engine_ms".into(),
                json!({"prepare": prepare_ms, "resolve": resolve_ms}),
            );
            journal.event("tick", row)?;
            for record in resolution.arbiter {
                arbiter.event("arbiter", record.as_object().cloned().unwrap_or_default())?;
            }
        }
        timings.push(TickTiming {
            prepare_ms,
            resolve_ms,
        });
    }
    let mut report = None;
    if let Some((mut journal, arbiter)) = journals {
        journal.event(
            "match_finished",
            fields! {"world" => game.snapshot(options.static_every_tick), "elapsed_seconds" => origin.elapsed().as_secs_f64(), "fingerprint" => game.fingerprint()},
        )?;
        let codes: Map<String, Value> = names.iter().map(|n| (n.clone(), json!(0))).collect();
        journal.event(
            "worker_exit",
            fields! {"codes" => codes, "external" => names},
        )?;
        let path = journal.path.clone();
        journal.finish()?;
        arbiter.finish()?;
        report = Some(game.summarize(&path)?);
    }
    Ok((timings, report, game))
}
