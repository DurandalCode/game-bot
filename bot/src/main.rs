//! `game-bot-harness run` — the Rust game bot.
//!
//! Exit codes: 0 finished or stopped, 1 failure, 2 usage, 3 another sender owns the match (`SLOT_BUSY`),
//! 75 test fault injection.

mod options;

use escape_bench::convoy::Style;
use game_bot_harness::core::{Core, Counters, Shared};
use game_bot_harness::escape::Escape;
use game_bot_harness::policy::{Fixed, Policy};
use game_bot_harness::snake::{SearchSettings, Snake};
use game_bot_harness::surveyor::Surveyor;
use game_bot_harness::{contract, control, game, http, store};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Read;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const USAGE: &str = "usage: game-bot-harness run --data DIR [--env-file FILE] [--api-file FILE] [--arena URL] [--match-id ID] [--contract live|datsescape]
  [--token-env VAR] [--policy snake|fixed|escape|surveyor|pack|ring|customs2|customs21|customs22|customs23|customs24|customs25|courier|courier2|convoy|convoy-fast|convoy-pulse|convoy-raid|convoy-wave|convoy-switch|cartographer|caravan|economist|economist-pvp|atlas-raid|atlas-rescue|tide-cash|tide-finale|tide-weak|tide-paid|tide-bank|tide-early|tide-route|tide-supply|tide-open|tide-route310|tide-open310|tide-gate|tide-medic|tide-shelter|tide-trace|tide-window|tide-guide|tide-screen|tide-guard|tide-near|tide-freight25|tide-first|tide-rich|tide-cache|tide-stock|tide-lane|tide-march|tide-drive|tide-express|tide-clinic|tide-basket|tide-column|tide-sustain|tide-prospect|tide-topup|tide-cove|tide-haven|tide-ferry|tide-late|tide-orbit|tide-freight|tide-flow|tide-cure|tide-phase|tide-peek|tide-prism|tide-relay|tide-salvage|switch24|adaptive] [--strategy-file FILE] [--control-port N] [--no-control] [--analyst] [--review-every N]
  [--review-timeout-s S] [--depth N] [--width N] [--budget-ms MS] [--workers N] [--send-margin-ms MS]
  [--seed N] [--turns N]
Test-only faults: GAME_BOT_HARNESS_FAULT=planner_fail@T,crash_after_send@T,stop_before_report";

struct Args {
    data: PathBuf,
    arena: String,
    match_id: String,
    contract: String,
    token_env: Option<String>,
    strategy_file: Option<PathBuf>,
    policy: String,
    control_port: u16,
    control: bool,
    analyst: bool,
    review_every: i64,
    review_timeout: f64,
    search: SearchSettings,
    send_margin_ms: u64,
    seed: Value,
    turns: Value,
    observe_wait_ms: Option<u64>,
    api_file: Option<PathBuf>,
    env: BTreeMap<String, String>,
}

fn parse() -> Result<Args, String> {
    let mut raw = std::env::args().skip(1);
    if raw.next().as_deref() != Some("run") {
        return Err(USAGE.into());
    }
    let mut env_path = None;
    let mut cli = BTreeMap::new();
    while let Some(flag) = raw.next() {
        if flag == "--no-control" {
            cli.insert("GAME_BOT_CONTROL", "false".into());
            continue;
        }
        if flag == "--analyst" || flag == "--no-analyst" {
            cli.insert("GAME_BOT_ANALYST", (flag == "--analyst").to_string());
            continue;
        }
        let value = raw
            .next()
            .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        let key = match flag.as_str() {
            "--env-file" => {
                env_path = Some(PathBuf::from(value));
                continue;
            }
            "--data" => "GAME_BOT_DATA",
            "--arena" => "GAME_BOT_ARENA",
            "--api-file" => "GAME_BOT_API_FILE",
            "--match-id" => "GAME_BOT_MATCH_ID",
            "--contract" => "GAME_BOT_CONTRACT",
            "--token-env" => "GAME_BOT_TOKEN_ENV",
            "--strategy-file" => "GAME_BOT_STRATEGY_FILE",
            "--policy" => "GAME_BOT_POLICY",
            "--control-port" => "GAME_BOT_CONTROL_PORT",
            "--review-every" => "GAME_BOT_REVIEW_EVERY",
            "--review-timeout-s" => "GAME_BOT_REVIEW_TIMEOUT_S",
            "--depth" => "GAME_BOT_DEPTH",
            "--width" => "GAME_BOT_WIDTH",
            "--budget-ms" => "GAME_BOT_BUDGET_MS",
            "--workers" => "GAME_BOT_WORKERS",
            "--send-margin-ms" => "GAME_BOT_SEND_MARGIN_MS",
            "--observe-wait-ms" => "GAME_BOT_OBSERVE_WAIT_MS",
            "--seed" => "GAME_BOT_SEED",
            "--turns" => "GAME_BOT_TURNS",
            _ => return Err(format!("unknown flag {flag}\n{USAGE}")),
        };
        cli.insert(key, value);
    }
    let file = options::load_env(
        env_path.as_deref().unwrap_or(std::path::Path::new(".env")),
        env_path.is_some(),
    )?;
    let get = |key| {
        cli.get(key)
            .cloned()
            .or_else(|| options::setting(&file, key))
            .filter(|value| !value.is_empty())
    };
    let text = |key, default: &str| get(key).unwrap_or_else(|| default.to_owned());
    let parse_i64 = |key| {
        get(key)
            .map(|value| {
                value
                    .parse::<i64>()
                    .map_err(|_| format!("{key} must be an integer"))
            })
            .transpose()
    };
    let parse_u64 = |key| {
        get(key)
            .map(|value| {
                value
                    .parse::<u64>()
                    .map_err(|_| format!("{key} must be a non-negative integer"))
            })
            .transpose()
    };
    let decimal = |key, default| -> Result<f64, String> {
        let value = get(key)
            .map(|value| {
                value
                    .parse::<f64>()
                    .map_err(|_| format!("{key} must be numeric"))
            })
            .transpose()?
            .unwrap_or(default);
        if !value.is_finite() || !(0.0..=u32::MAX as f64).contains(&value) {
            return Err(format!("{key} is out of range"));
        }
        Ok(value)
    };
    let flag = |key, default| match text(key, default).as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(format!("{key} must be true or false")),
    };
    let args = Args {
        data: text("GAME_BOT_DATA", ".game-bot").into(),
        arena: text("GAME_BOT_ARENA", ""),
        match_id: text("GAME_BOT_MATCH_ID", "harness"),
        contract: text("GAME_BOT_CONTRACT", "live"),
        token_env: get("GAME_BOT_TOKEN_ENV"),
        strategy_file: get("GAME_BOT_STRATEGY_FILE").map(PathBuf::from),
        policy: text("GAME_BOT_POLICY", "snake"),
        control_port: u16::try_from(parse_u64("GAME_BOT_CONTROL_PORT")?.unwrap_or(0))
            .map_err(|_| "GAME_BOT_CONTROL_PORT is out of range")?,
        control: flag("GAME_BOT_CONTROL", "true")?,
        analyst: flag("GAME_BOT_ANALYST", "false")?,
        review_every: parse_i64("GAME_BOT_REVIEW_EVERY")?.unwrap_or(20),
        review_timeout: decimal("GAME_BOT_REVIEW_TIMEOUT_S", 15.0)?,
        search: SearchSettings {
            depth: parse_u64("GAME_BOT_DEPTH")?.unwrap_or(6),
            width: parse_u64("GAME_BOT_WIDTH")?.unwrap_or(32),
            budget_ms: decimal("GAME_BOT_BUDGET_MS", 28.0)?,
            workers: parse_u64("GAME_BOT_WORKERS")?.unwrap_or(1),
        },
        send_margin_ms: parse_u64("GAME_BOT_SEND_MARGIN_MS")?.unwrap_or(15),
        observe_wait_ms: parse_u64("GAME_BOT_OBSERVE_WAIT_MS")?,
        api_file: get("GAME_BOT_API_FILE").map(PathBuf::from),
        seed: json!(parse_i64("GAME_BOT_SEED")?),
        turns: json!(parse_i64("GAME_BOT_TURNS")?),
        env: file,
    };
    if args.arena.is_empty() {
        return Err(format!("--arena or GAME_BOT_ARENA is required\n{USAGE}"));
    }
    Ok(args)
}

fn random_token() -> String {
    let mut bytes = [0u8; 16];
    if File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_err()
    {
        let seed = store::now_seconds().to_bits() ^ u64::from(std::process::id());
        bytes[..8].copy_from_slice(&seed.to_le_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn run() -> Result<ExitCode, String> {
    let args = match parse() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return Ok(ExitCode::from(2));
        }
    };
    std::fs::create_dir_all(&args.data).map_err(|e| e.to_string())?;
    let data = args.data.canonicalize().map_err(|e| e.to_string())?;
    let paths = store::Paths::new(&data, &args.match_id).map_err(|e| e.to_string())?;

    // One sender per match: the lock is held for the life of the process and released by the OS.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.file(".lock"))
        .map_err(|e| e.to_string())?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            eprintln!(
                "SLOT_BUSY: another sender owns match {} in {}",
                args.match_id,
                data.display()
            );
            return Ok(ExitCode::from(3));
        }
        Err(TryLockError::Error(error)) => return Err(error.to_string()),
    }

    let token_env = args
        .token_env
        .as_deref()
        .unwrap_or(if args.contract == "datsescape" {
            "DATS_TEAM_TOKEN"
        } else {
            "GAME_BOT_LIVE_TOKEN"
        });
    let token = options::setting(&args.env, token_env).filter(|token| !token.is_empty());
    let convoy = Style::named(&args.policy);
    let experiment = Surveyor::experiment(&args.policy);
    let squad_policy = experiment.is_some() || convoy.is_some() || matches!(
        args.policy.as_str(),
        "surveyor" | "pack" | "ring" | "customs2" | "customs21" | "customs22" | "customs23" | "customs24" | "customs25" | "courier" | "courier2"
    );
    if squad_policy && args.arena.starts_with("https://") && token.is_none() {
        return Err(format!("set {token_env} before launching {} on the server", args.policy));
    }
    let mut secrets: Vec<String> = [
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "ANTHROPIC_API_KEY",
        "DATS_TOKEN",
        "DATS_TEAM_TOKEN",
    ]
    .iter()
    .filter_map(|key| options::setting(&args.env, key))
    .collect();
    secrets.extend(token.clone());
    let api =
        contract::HttpConfig::from_file(args.api_file.as_deref(), args.contract == "datsescape")?;
    let mut contract = contract::build_with_http(&args.contract, &args.arena, token, api)?;
    let control_token = random_token();
    secrets.push(control_token.clone());
    contract
        .record_raw(&paths.file(".raw.jsonl"), secrets.clone())
        .map_err(|e| format!("raw log: {e}"))?;

    let initial = match &args.strategy_file {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => json!({}),
    };
    let (policy, initial): (Box<dyn Policy>, Value) = match args.policy.as_str() {
        "snake" => {
            let policy = Snake::new(args.search);
            let initial = policy.initial_strategy(&initial)?;
            (Box::new(policy), initial)
        }
        "fixed" => (Box::new(Fixed), Fixed.normalize_strategy(&initial)?),
        "escape" => (Box::new(Escape::default()), Escape::default().normalize_strategy(&initial)?),
        _ if squad_policy => {
            if args.contract != "datsescape" || args.analyst {
                return Err(format!("{} requires --contract datsescape and --no-analyst", args.policy));
            }
            let policy = match args.policy.as_str() {
                "courier" => Surveyor::courier(),
                "courier2" => Surveyor::courier2(),
                "customs2" => Surveyor::customs2(),
                "customs21" => Surveyor::customs21(),
                "customs22" => Surveyor::customs22(),
                "customs23" => Surveyor::customs23(),
                "customs24" => Surveyor::customs24(),
                "customs25" => Surveyor::customs25(),
                "ring" => Surveyor::ring(),
                "pack" => Surveyor::pack(),
                "surveyor" => Surveyor::default(),
                _ => experiment.unwrap_or_else(|| Surveyor::convoy(convoy.expect("validated convoy policy"))),
            };
            let initial = policy.normalize_strategy(&initial)?;
            (Box::new(policy), initial)
        }
        other => return Err(format!("unknown policy {other}; use snake, fixed, escape, surveyor, pack, ring, customs2, customs21, customs22, customs23, customs24, customs25, courier, courier2, cartographer, caravan, economist, economist-pvp, atlas-raid, atlas-rescue, tide-cash, tide-finale, tide-weak, tide-paid, tide-bank, tide-early, tide-route, tide-supply, tide-open, tide-route310, tide-open310, tide-gate, tide-medic, tide-shelter, tide-trace, tide-window, tide-guide, tide-screen, tide-guard, tide-near, tide-freight25, tide-first, tide-rich, tide-cache, tide-stock, tide-lane, tide-march, tide-drive, tide-express, tide-clinic, tide-basket, tide-column, tide-sustain, tide-prospect, tide-topup, tide-cove, tide-haven, tide-ferry, tide-late, tide-orbit, tide-freight, tide-flow, tide-cure, tide-phase, tide-peek, tide-prism, tide-relay, tide-salvage, switch24, adaptive or a convoy policy")),
    };

    let events = store::read_events(&paths.file(".jsonl")).map_err(|e| e.to_string())?;
    let replay = store::replay(&events);
    let journal = store::Journal::open(&paths, secrets).map_err(|e| e.to_string())?;
    let revisions = store::Revisions::open(&paths, &initial).map_err(|e| e.to_string())?;
    policy
        .normalize_strategy(&revisions.current().strategy)
        .map_err(|error| format!("saved strategy does not fit the selected policy: {error}"))?;

    let inherited = args.arena == http::INHERITED_ARENA;
    let listener = if args.control && (!inherited || args.control_port != 0) {
        Some(
            TcpListener::bind(("127.0.0.1", args.control_port))
                .map_err(|error| format!("bind bot control: {error}"))?,
        )
    } else {
        None
    };
    let core = Arc::new(Core {
        match_id: args.match_id.clone(),
        contract: args.contract.clone(),
        control_token: control_token.clone(),
        policy,
        journal: Mutex::new(journal),
        revisions: Mutex::new(revisions),
        shared: Mutex::new(Shared {
            status: "running".into(),
            stop: false,
            paused: false,
            round_id: None,
            tick: 0,
            points: Value::Null,
            scores: json!({}),
            collisions: Value::Null,
            counts: Counters::default(),
            planning_ms: Vec::new(),
            review_requested: false,
            pending: None,
            review_results: VecDeque::new(),
            next_review_id: 0,
            analyst_enabled: args.analyst,
        }),
        signal: Condvar::new(),
        paths,
    });
    {
        let mut shared = core.shared();
        shared.counts.sends = replay.sends as u64;
        shared.counts.accepted = replay.accepted as u64;
    }
    if replay.events > 0 {
        core.log_with("resumed", json!({
            "policy": args.policy, "previous_events": replay.events, "previous_sends": replay.sends,
            "highest_sent": replay.highest_sent, "finished_rounds": replay.finished_rounds.len(),
            "unconfirmed": replay.unconfirmed.iter().map(|(round, tick, action)| json!({"round_id": round, "tick": tick, "action": action})).collect::<Vec<_>>(),
            "strategy_revision": core.revisions().current().number, "pid": std::process::id(),
        }), true);
    } else {
        core.log_with("match_started", json!({
            "bot": "rust-harness", "contract": contract.name(), "policy": args.policy, "seed": args.seed, "turns": args.turns,
            "strategy_revision": 1, "pid": std::process::id(),
        }), true);
    }
    if let Some(listener) = listener {
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        control::spawn(core.clone(), listener);
        let control_file = json!({"port": port, "token": control_token, "pid": std::process::id(),
            "match_id": args.match_id, "contract": args.contract});
        store::write_atomic(&core.paths.file(".control.json"), &control_file.to_string())
            .map_err(|e| e.to_string())?;
    }

    let faults = game::Faults::parse(
        &options::setting(&args.env, "GAME_BOT_HARNESS_FAULT").unwrap_or_default(),
    );
    let settings = game::Settings {
        send_margin: Duration::from_millis(args.send_margin_ms),
        observe_wait: Duration::from_millis(args.observe_wait_ms.unwrap_or(if inherited {
            30_000
        } else {
            3_000
        })),
        review_every: args.review_every,
        review_timeout: Duration::from_secs_f64(args.review_timeout),
        faults,
        max_turns: args.turns.as_u64(),
    };
    let mut game = game::Game::new(core.clone(), contract, settings, replay);
    let result = game.run();
    let status = match &result {
        Ok(status) => status.clone(),
        Err(error) => {
            core.log_with("match_error", json!({"error": error}), true);
            "failed".into()
        }
    };
    {
        let mut shared = core.shared();
        shared.status = status.clone();
        shared.pending = None;
    }
    core.signal.notify_all();
    let summary = core.summary();
    core.log_with(
        "match_finished",
        json!({"status": status, "summary": summary}),
        true,
    );
    let _ = store::write_atomic(&core.paths.file(".status.json"), &core.status().to_string());
    drop(lock);
    Ok(if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn main() -> ExitCode {
    let result = if std::env::args().nth(1).as_deref() == Some("shadow") {
        game_bot_harness::shadow::run(std::env::args().skip(2)).map(|()| ExitCode::SUCCESS)
    } else {
        run()
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("game-bot-harness: {error}");
            ExitCode::from(1)
        }
    }
}
