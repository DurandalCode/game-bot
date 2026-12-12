//! `dats-arena` — command-line entry point of the shadow engine.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

use dats_engine::arena::{self, ArenaOptions, Clock, TickTiming};
use dats_engine::bots::{play_http, OneStep};
use dats_engine::mechanic::{self, GameState, MatchConfig};
use dats_engine::replay;
use dats_engine::snake::SnakeGame;

#[derive(Parser)]
#[command(
    name = "dats-arena",
    about = "Shadow game engine and HTTP arena for the DatsEscape testbed"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone)]
struct WorldArgs {
    /// Mechanic id (see `dats-arena mechanics`).
    #[arg(long, default_value = "snake3d")]
    mechanic: String,
    /// Layout: sparse | py-arena | py-shared | py-large.
    #[arg(long, default_value = "sparse")]
    layout: String,
    /// Map size X,Y,Z (sparse / py-arena).
    #[arg(long, value_delimiter = ',', num_args = 1..=3)]
    size: Option<Vec<i32>>,
    #[arg(long, default_value_t = 1)]
    seed: i64,
    #[arg(long, default_value_t = 600)]
    turns: u32,
    /// Roster JSON {name: profile metadata}; its keys are the participants.
    #[arg(long)]
    roster: Option<PathBuf>,
    /// Number of generated participants when no roster is given.
    #[arg(long, default_value_t = 24)]
    participants: usize,
    #[arg(long)]
    obstacles: Option<i64>,
    #[arg(long)]
    food: Option<i64>,
    #[arg(long)]
    lives: Option<i64>,
    /// fixed | hidden | announced | wrap | apples-and-collisions
    #[arg(long, default_value = "fixed")]
    rule_scenario: String,
    #[arg(long)]
    shuffle_rules: bool,
    /// JSON file with a list of rule changes {effective_tick, changes, visibility, reason}.
    #[arg(long)]
    schedule: Option<PathBuf>,
    /// Initial rules as JSON, e.g. '{"premium_reward":2}'.
    #[arg(long)]
    rules: Option<String>,
    /// movement | movement-compound
    #[arg(long)]
    motion: Option<String>,
    /// Extra mechanic options as a JSON object (merged last).
    #[arg(long)]
    options: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// List compiled mechanics.
    Mechanics,
    /// Create a world and print its fingerprint, counts, build time and memory.
    World {
        #[command(flatten)]
        world: WorldArgs,
    },
    /// Check moves out of every face, edge and corner of the map (incl. top Z layers).
    Bounds {
        #[arg(long, value_delimiter = ',', num_args = 1..=3, default_values_t = vec![300, 300, 90])]
        size: Vec<i32>,
    },
    /// Run an HTTP arena with the live-match contract.
    Serve {
        #[command(flatten)]
        world: WorldArgs,
        #[arg(long, default_value_t = 300)]
        tick_ms: u64,
        /// wall (monotonic deadlines) or logical (close when everyone submitted).
        #[arg(long, default_value = "wall")]
        clock: String,
        #[arg(long, default_value_t = 10_000)]
        logical_timeout_ms: u64,
        /// Worker command template; {url} {name} {seed} {tick_ms} are substituted.
        #[arg(long)]
        worker: Option<String>,
        /// JSON array of worker arguments, for paths or values containing spaces.
        #[arg(long, conflicts_with = "worker")]
        worker_argv: Option<String>,
        #[arg(long)]
        worker_dir: Option<PathBuf>,
        /// Participants NOT started by --worker (they connect with tokens.json).
        #[arg(long, value_delimiter = ',')]
        external: Vec<String>,
        #[arg(long, default_value = ".game-bot")]
        data_dir: PathBuf,
        /// TCP address, stdio for inherited worker sockets, or auto for TCP with managed-worker fallback.
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: String,
        /// Repeat obstacles in every tick world: auto | always | never.
        #[arg(long, default_value = "auto")]
        static_every_tick: String,
        #[arg(long, default_value_t = 25)]
        ready_timeout_s: u64,
    },
    /// Fast in-process series with built-in Rust players (logical ticks, no HTTP).
    Simulate {
        #[command(flatten)]
        world: WorldArgs,
        /// Write match.jsonl.gz/report.json into this directory.
        #[arg(long)]
        journal: Option<PathBuf>,
        #[arg(long, default_value = "auto")]
        static_every_tick: String,
        /// Built-in player: one-step (food/safety heuristic) or random (legal random moves, many collisions).
        #[arg(long, default_value = "one-step")]
        policy: String,
    },
    /// Replay recorded journals through the Rust engine and compare transitions.
    Replay {
        files: Vec<PathBuf>,
        /// Seed for `game-bot run` logs (they do not record it); default: search 0..=1000.
        #[arg(long)]
        seed: Option<i64>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Reference Rust HTTP player.
    Bot {
        #[arg(long)]
        tokens: PathBuf,
        /// Names to play (default: all in tokens.json).
        #[arg(long, value_delimiter = ',')]
        name: Vec<String>,
    },
}

fn peak_rss_mb() -> f64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let raw = usage.ru_maxrss as f64;
    if cfg!(target_os = "macos") {
        raw / (1024.0 * 1024.0)
    } else {
        raw / 1024.0
    }
}

fn participants(args: &WorldArgs) -> Result<(Vec<String>, IndexMap<String, Value>)> {
    if let Some(path) = &args.roster {
        let roster: IndexMap<String, Value> = serde_json::from_slice(&std::fs::read(path)?)?;
        let mut names: Vec<String> = roster.keys().cloned().collect();
        names.truncate(args.participants.max(1).min(names.len()));
        let profiles = names
            .iter()
            .map(|n| (n.clone(), roster[n].clone()))
            .collect();
        return Ok((names, profiles));
    }
    let names: Vec<String> = (0..args.participants)
        .map(|i| format!("rust-{i:02}"))
        .collect();
    let profiles = names
        .iter()
        .map(|n| {
            (
                n.clone(),
                json!({"family": "rust-one-step", "backend": "rust", "model": null}),
            )
        })
        .collect();
    Ok((names, profiles))
}

fn options(args: &WorldArgs) -> Result<Map<String, Value>> {
    let mut o = Map::new();
    o.insert("layout".into(), json!(args.layout));
    if let Some(s) = &args.size {
        anyhow::ensure!(s.len() == 3, "--size requires X,Y,Z");
        o.insert("size".into(), json!(s));
    }
    for (k, v) in [
        ("obstacles", args.obstacles),
        ("food", args.food),
        ("lives", args.lives),
    ] {
        if let Some(v) = v {
            o.insert(k.into(), json!(v));
        }
    }
    o.insert("rule_scenario".into(), json!(args.rule_scenario));
    o.insert("shuffle_rules".into(), json!(args.shuffle_rules));
    if let Some(path) = &args.schedule {
        o.insert(
            "schedule".into(),
            serde_json::from_slice(&std::fs::read(path)?)?,
        );
    }
    if let Some(r) = &args.rules {
        o.insert("rules".into(), serde_json::from_str(r)?);
    }
    if let Some(m) = &args.motion {
        o.insert("motion".into(), json!(m));
    }
    if let Some(extra) = &args.options {
        let extra: Map<String, Value> = serde_json::from_str(extra)?;
        o.extend(extra);
    }
    Ok(o)
}

fn new_match_id(seed: i64) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("rs-{seed}-{:x}", nanos & 0xffff_ffff_ffff)
}

fn create(
    args: &WorldArgs,
) -> Result<(
    Box<dyn GameState>,
    IndexMap<String, Value>,
    Map<String, Value>,
    f64,
)> {
    let (names, profiles) = participants(args)?;
    let opts = options(args)?;
    let config = MatchConfig {
        match_id: new_match_id(args.seed),
        seed: args.seed as i128,
        turns: args.turns,
        participants: names,
        options: opts.clone(),
    };
    let started = Instant::now();
    let game = mechanic::find(&args.mechanic)?.create(&config)?;
    let build_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok((game, profiles, opts, build_ms))
}

fn static_flag(flag: &str, game: &dyn GameState) -> bool {
    match flag {
        "always" => true,
        "never" => false,
        _ => game.static_layers()["obstacles"]
            .as_array()
            .is_none_or(|a| a.len() <= 5000),
    }
}

fn percentile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((values.len() - 1) as f64 * q).round() as usize;
    values[idx]
}

fn timing_summary(timings: &[TickTiming]) -> Value {
    let mut prepare: Vec<f64> = timings.iter().map(|t| t.prepare_ms).collect();
    let mut resolve: Vec<f64> = timings.iter().map(|t| t.resolve_ms).collect();
    let mut total: Vec<f64> = timings
        .iter()
        .map(|t| t.prepare_ms + t.resolve_ms)
        .collect();
    json!({
        "ticks": timings.len(),
        "prepare_ms": {"p50": percentile(&mut prepare, 0.5), "p95": percentile(&mut prepare, 0.95), "max": percentile(&mut prepare, 1.0)},
        "resolve_ms": {"p50": percentile(&mut resolve, 0.5), "p95": percentile(&mut resolve, 0.95), "max": percentile(&mut resolve, 1.0)},
        "tick_ms": {"p50": percentile(&mut total, 0.5), "p95": percentile(&mut total, 0.95), "max": percentile(&mut total, 1.0)},
    })
}

fn bounds(size: [i32; 3]) -> Result<Value> {
    use dats_engine::geom::DIRECTIONS;
    let mut rows = Vec::new();
    let mut ok = true;
    let xs = [0, size[0] / 2, size[0] - 1];
    let ys = [0, size[1] / 2, size[1] - 1];
    let zs = [0, 1, size[2] / 2, size[2] - 2, size[2] - 1];
    for wrap in [false, true] {
        let mut checked = 0;
        let mut wall_hits = 0;
        let mut wraps = 0;
        for &x in &xs {
            for &y in &ys {
                for &z in &zs {
                    for (action, d) in DIRECTIONS {
                        let mut o = Map::new();
                        o.insert("layout".into(), json!("sparse"));
                        o.insert("size".into(), json!(size));
                        o.insert("obstacles".into(), json!(0));
                        o.insert("food".into(), json!(0));
                        o.insert("rules".into(), json!({"horizontal_wrap": wrap}));
                        let config = MatchConfig {
                            match_id: "bounds".into(),
                            seed: 1,
                            turns: 3,
                            participants: vec!["probe".into()],
                            options: o,
                        };
                        let mut game = SnakeGame::create(&config)?;
                        game.snakes[0].body = std::collections::VecDeque::from([[x, y, z]]);
                        let nominal = [x + d[0], y + d[1], z + d[2]];
                        let outside = !dats_engine::geom::inside(nominal, size);
                        let mut actions = IndexMap::new();
                        actions.insert("probe".to_string(), action.to_string());
                        let res = game.advance(&actions)?;
                        let o = &res.outcomes["probe"];
                        let collided = o["collision"] == json!(true);
                        let horizontal = d[2] == 0;
                        let expect_collision = outside && !(wrap && horizontal);
                        checked += 1;
                        if collided {
                            wall_hits += 1;
                        }
                        if outside && !collided {
                            wraps += 1;
                            let expected = [
                                nominal[0].rem_euclid(size[0]),
                                nominal[1].rem_euclid(size[1]),
                                nominal[2],
                            ];
                            if o["head"] != json!(expected) {
                                ok = false;
                            }
                        }
                        if collided != expect_collision {
                            ok = false;
                            rows.push(json!({"from": [x, y, z], "action": action, "wrap": wrap, "collision": collided}));
                        }
                        if collided && res.extra["collision_causes"]["probe"] != json!(["wall"]) {
                            ok = false;
                        }
                    }
                }
            }
        }
        rows.push(json!({"horizontal_wrap": wrap, "moves_checked": checked, "wall_collisions": wall_hits, "edge_wraps": wraps}));
    }
    Ok(json!({"size": size, "all_as_expected": ok, "z_layers_checked": zs, "summary": rows}))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Mechanics => {
            for m in mechanic::registry() {
                println!("{}\t{}", m.id(), m.describe());
            }
        }
        Command::World { world } => {
            let (game, _, opts, build_ms) = create(&world)?;
            let snap = game.snapshot(false);
            let statics = game.static_layers();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "map": game.map(), "seed": world.seed, "participants": game.participants().len(),
                    "fingerprint": game.fingerprint(), "obstacles": statics["obstacles"].as_array().map(Vec::len),
                    "food": snap["food"].as_array().map(Vec::len), "build_ms": build_ms, "peak_rss_mb": peak_rss_mb(),
                    "seats": snap["snakes"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v["body"][0].clone())).collect::<Map<_, _>>()),
                    "options": opts,
                }))?
            );
        }
        Command::Bounds { size } => {
            anyhow::ensure!(
                size.len() == 3 && size.iter().all(|n| *n > 0),
                "--size requires three positive dimensions"
            );
            let report = bounds([size[0], size[1], size[2]])?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report["all_as_expected"] != json!(true) {
                bail!("boundary check failed");
            }
        }
        Command::Serve {
            world,
            tick_ms,
            clock,
            logical_timeout_ms,
            worker,
            worker_argv,
            worker_dir,
            external,
            data_dir,
            bind,
            static_every_tick,
            ready_timeout_s,
        } => {
            let worker = match worker_argv {
                Some(argv) => Some(serde_json::from_str::<Vec<String>>(&argv)?),
                None => {
                    worker.map(|command| command.split_whitespace().map(str::to_owned).collect())
                }
            };
            let (game, profiles, opts, build_ms) = create(&world)?;
            let directory = data_dir.join("live-rs").join(game.match_id());
            let clock = match clock.as_str() {
                "wall" => Clock::Wall,
                "logical" => Clock::Logical {
                    timeout_ms: logical_timeout_ms,
                },
                other => bail!("unknown clock {other}"),
            };
            let names: HashSet<String> = game
                .participants()
                .into_iter()
                .filter(|n| !external.contains(n))
                .collect();
            let options = ArenaOptions {
                tick_ms,
                clock,
                directory: directory.clone(),
                profiles,
                ready_timeout: Duration::from_secs(ready_timeout_s),
                static_every_tick: static_flag(&static_every_tick, game.as_ref()),
                bind,
                worker,
                worker_participants: Some(names),
                worker_dir,
                engine_options: Value::Object(opts),
            };
            eprintln!(
                "world {} built in {build_ms:.1} ms, fingerprint {}",
                game.match_id(),
                game.fingerprint()
            );
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let result = runtime.block_on(arena::serve(game, options))?;
            let summary = json!({
                "directory": result.directory, "journal": result.journal, "url": result.url,
                "build_ms": build_ms, "peak_rss_mb": peak_rss_mb(), "engine": timing_summary(&result.timings),
                "report": result.report.as_ref().map(|r| json!({
                    "commands_accepted": r["commands_accepted"], "commands_missing": r["commands_missing"],
                    "rejected": r["rejected"], "close_overrun_p95_ms": r["close_overrun_p95_ms"],
                    "median_remaining_ms": r["median_remaining_ms"], "collisions": r["collisions"],
                    "successful_wraps": r["successful_wraps"], "rule_changes": r["rule_changes"].as_array().map(Vec::len),
                    "winner": r["standings"][0],
                })),
            });
            std::fs::write(
                directory.join("engine-stats.json"),
                serde_json::to_string_pretty(&summary)?,
            )?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        Command::Simulate {
            world,
            journal,
            static_every_tick,
            policy,
        } => {
            let (game, profiles, opts, build_ms) = create(&world)?;
            let rss_after_build = peak_rss_mb();
            let fingerprint = game.fingerprint();
            let options = ArenaOptions {
                tick_ms: 0,
                clock: Clock::Logical { timeout_ms: 0 },
                directory: journal.clone().unwrap_or_default(),
                profiles,
                ready_timeout: Duration::ZERO,
                static_every_tick: static_flag(&static_every_tick, game.as_ref()),
                bind: String::new(),
                worker: None,
                worker_participants: None,
                worker_dir: None,
                engine_options: Value::Object(opts),
            };
            let started = Instant::now();
            let (timings, report, game) = {
                let bot = OneStep::default();
                let rng = std::cell::RefCell::new(dats_engine::pyrand::PyRandom::new(
                    world.seed as i128 ^ 0x5eed,
                ));
                let choose = |_: &str, view: &Value| -> Option<Value> {
                    if policy == "random" {
                        let body = view["body"].as_array()?;
                        let head = dats_engine::geom::parse_point(body.first()?)?;
                        let neck = body.get(1).and_then(dats_engine::geom::parse_point);
                        let legal: Vec<&str> = dats_engine::geom::DIRECTIONS
                            .iter()
                            .filter(|(_, d)| Some(dats_engine::geom::add(head, *d)) != neck)
                            .map(|(n, _)| *n)
                            .collect();
                        let i = rng.borrow_mut().choice_index(legal.len());
                        Some(json!(legal[i]))
                    } else {
                        bot.choose(view).map(|a| json!(a))
                    }
                };
                arena::run_local(game, journal.as_deref(), &options, &choose)?
            };
            let elapsed = started.elapsed().as_secs_f64();
            let summary = json!({
                "map": game.map(), "seed": world.seed, "turns": world.turns, "participants": game.participants().len(),
                "fingerprint": fingerprint, "build_ms": build_ms, "peak_rss_mb_after_build": rss_after_build,
                "peak_rss_mb": peak_rss_mb(), "elapsed_s": elapsed, "engine": timing_summary(&timings),
                "scores": game.scores(), "progress": game.progress(),
                "report": report.as_ref().map(|r| json!({"collisions": r["collisions"], "rule_changes": r["rule_changes"].as_array().map(Vec::len), "successful_wraps": r["successful_wraps"]})),
            });
            if let Some(dir) = &journal {
                std::fs::write(
                    dir.join("engine-stats.json"),
                    serde_json::to_string_pretty(&summary)?,
                )?;
            }
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        Command::Replay { files, seed, out } => {
            let mut results = Vec::new();
            let mut totals: IndexMap<&str, u64> = IndexMap::new();
            let mut files_with_mismatch = 0;
            for file in &files {
                let r = replay::replay_file(file, seed.map(|s| s as i128))
                    .with_context(|| format!("replay {}", file.display()))?;
                for key in [
                    "ticks",
                    "transitions",
                    "collisions",
                    "rewards",
                    "respawns",
                    "wraps",
                    "redirects",
                    "rule_activations",
                    "observations_compared",
                    "worlds_compared",
                    "mismatch_count",
                ] {
                    *totals.entry(key).or_default() += r[key].as_u64().unwrap_or(0);
                }
                if r["mismatch_count"].as_u64().unwrap_or(0) > 0
                    || r["initial_world_reproduced"] != json!(true)
                {
                    files_with_mismatch += 1;
                }
                eprintln!(
                    "{}\t{}\tinitial={}\tticks={}\tmismatches={}",
                    r["kind"].as_str().unwrap_or(""),
                    file.file_name().and_then(|f| f.to_str()).unwrap_or(""),
                    r["initial_world_reproduced"],
                    r["ticks"],
                    r["mismatch_count"]
                );
                results.push(r);
            }
            let summary = json!({"files": files.len(), "files_with_mismatch": files_with_mismatch, "totals": totals, "results": results});
            if let Some(out) = out {
                std::fs::write(&out, serde_json::to_string_pretty(&summary)?)?;
            }
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"files": files.len(), "files_with_mismatch": files_with_mismatch, "totals": totals})
                )?
            );
        }
        Command::Bot { tokens, name } => {
            let file: Value = serde_json::from_slice(&std::fs::read(&tokens)?)?;
            let url = file["url"].as_str().context("url")?.to_string();
            let all = file["tokens"].as_object().context("tokens")?.clone();
            let names: Vec<String> = if name.is_empty() {
                all.keys().cloned().collect()
            } else {
                name
            };
            let handles: Vec<_> = names
                .into_iter()
                .map(|n| {
                    let token = all[&n].as_str().unwrap_or("").to_string();
                    let url = url.clone();
                    std::thread::spawn(move || (n, play_http(&url, &token, &OneStep::default())))
                })
                .collect();
            let mut out = Map::new();
            for h in handles {
                let (n, r) = h
                    .join()
                    .map_err(|_| anyhow::anyhow!("bot thread panicked"))?;
                out.insert(n, r.unwrap_or_else(|e| json!({"error": e.to_string()})));
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
    }
    Ok(())
}
