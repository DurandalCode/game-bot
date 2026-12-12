use escape_engine::bots::Policy;
use escape_engine::params::Params;
use escape_engine::{runner, shadow};
use rayon::prelude::*;
use std::io::Read;

fn usage() -> ! {
    eprintln!(
        "usage:
  escape shadow [--params P.json|--profile NAME] JOURNAL.jsonl[.gz]...   replay accepted turns,
                compare per mouse (bot journal, {{arena, command}} rows, or a raw request log);
                default profile test-server
  escape profile NAME                       print a profile as JSON (local-123, test-server, test-server-911, test-server-v2, test-server-7x8, test-server-7x8-speed8)
  escape map    [--profile NAME] [--seed N] [--window X,Y,W,H]   generated map: stats and an ASCII window
  escape play   [--params P.json] [--seed N] [--turns N] [--policies collector,raider,...] [--out DIR]
  escape league [--params P.json] [--seeds A..B] [--turns N] --policies a,b,...   (parallel matches)"
    );
    std::process::exit(2)
}

fn read_text(path: &str) -> std::io::Result<String> {
    let mut s = String::new();
    let f = std::fs::File::open(path)?;
    if path.ends_with(".gz") {
        flate2::read::GzDecoder::new(f).read_to_string(&mut s)?;
    } else {
        std::io::BufReader::new(f).read_to_string(&mut s)?;
    }
    Ok(s)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };
    let mut params_path = None;
    let mut seed = 1u64;
    let mut seeds = (1u64, 8u64);
    let mut turns = None;
    let mut policies = vec![Policy::Collector, Policy::Raider, Policy::Collector, Policy::Raider];
    let mut out = None;
    let mut profile = None;
    let mut window = None;
    let mut files = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let next = |i: &mut usize| {
            *i += 1;
            args.get(*i).cloned().unwrap_or_else(|| usage())
        };
        match args[i].as_str() {
            "--params" => params_path = Some(next(&mut i)),
            "--seed" => seed = next(&mut i).parse().unwrap_or_else(|_| usage()),
            "--seeds" => {
                let s = next(&mut i);
                let (a, b) = s.split_once("..").unwrap_or_else(|| usage());
                seeds = (a.parse().unwrap(), b.parse().unwrap());
            }
            "--turns" => turns = Some(next(&mut i).parse().unwrap_or_else(|_| usage())),
            "--policies" => {
                policies = next(&mut i).split(',').map(|s| Policy::parse(s).unwrap_or_else(|| usage())).collect();
            }
            "--out" => out = Some(next(&mut i)),
            "--profile" => profile = Some(next(&mut i)),
            "--window" => {
                let v: Vec<i32> = next(&mut i).split(',').map(|x| x.parse().unwrap_or_else(|_| usage())).collect();
                window = Some((v[0], v[1], v[2], v[3]));
            }
            s if s.starts_with("--") => usage(),
            s => files.push(s.to_string()),
        }
        i += 1;
    }
    if params_path.is_some() && profile.is_some() {
        usage();
    }
    // server logs are read with the server's rules unless told otherwise
    let fallback = if cmd == "shadow" { Some("test-server".to_string()) } else { None };
    let source = params_path.or(profile).or(fallback);
    let mut p = Params::load(source.as_deref()).expect("params");
    if let Some(t) = turns {
        p.turns = t;
    }
    match cmd.as_str() {
        "shadow" => {
            if files.is_empty() {
                usage();
            }
            let mut all = serde_json::Map::new();
            for f in &files {
                let text = read_text(f).unwrap_or_else(|e| panic!("{f}: {e}"));
                let journal = shadow::read_journal(&text);
                let rep = shadow::replay_journal(&journal, &p);
                all.insert(f.clone(), rep.to_json());
            }
            println!("{}", serde_json::to_string_pretty(&all).unwrap());
        }
        "play" => {
            let m = runner::play(&p, seed, &policies, out.is_some());
            if let Some(dir) = out {
                runner::write_journals(std::path::Path::new(&dir), &m).expect("write");
            }
            println!("{}", serde_json::to_string_pretty(&m.report).unwrap());
        }
        "league" => {
            let reports: Vec<_> = (seeds.0..=seeds.1).into_par_iter().map(|s| runner::play(&p, s, &policies, false).report).collect();
            let mut sum: std::collections::BTreeMap<String, (f64, f64, usize)> = Default::default();
            for r in &reports {
                for t in r["teams"].as_array().unwrap() {
                    let e = sum.entry(format!("{}:{}", t["team"].as_str().unwrap(), t["policy"].as_str().unwrap())).or_default();
                    e.0 += t["score"].as_f64().unwrap();
                    e.1 += t["place"].as_f64().unwrap();
                    e.2 += 1;
                }
            }
            let rows: Vec<_> = sum
                .iter()
                .map(|(k, (s, pl, n))| serde_json::json!({"team": k, "mean_score": s / *n as f64, "mean_place": pl / *n as f64, "matches": n}))
                .collect();
            let note = "omniscient local policies; engine check only, do not use to rank our strategies";
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({"diagnostic": note, "summary": rows, "matches": reports})).unwrap());
        }
        "profile" => {
            let name = files.first().unwrap_or_else(|| usage());
            let p = Params::profile(name).unwrap_or_else(|| usage());
            println!("{}", serde_json::to_string_pretty(&p).unwrap());
        }
        "map" => {
            let w0 = escape_engine::map::generate(&p, &mut escape_engine::model::Rng::new(seed));
            let g = &w0.grid;
            let floor = g.floor_cells().len();
            let spawn_cells: usize = g.spawns.iter().map(Vec::len).sum();
            let stats = serde_json::json!({
                "size": [g.w, g.h], "center": [g.center.0, g.center.1], "radius": g.radius,
                "outer_ring": g.outer_ring, "mid_ring": g.mid_ring, "floor_cells": floor,
                "spawn_zones": g.spawns.len(), "spawn_cells": spawn_cells,
                "coin_piles": w0.coins.len(), "cheese_piles": w0.cheese.len(), "items": w0.items.len(),
                "hatches": w0.traps.iter().filter(|t| t.kind == escape_engine::model::TrapKind::Hatch).count(),
                "teleports": w0.traps.iter().filter(|t| t.kind == escape_engine::model::TrapKind::Teleport).count(),
                "balls": w0.balls.len(),
                "exit_bfs_from_first_spawn": g.spawns.first().and_then(|z| {
                    let d = g.bfs(&[g.center]);
                    z.iter().filter_map(|&q| g.idx(q)).map(|i| d[i]).min()
                }),
            });
            println!("{}", serde_json::to_string_pretty(&stats).unwrap());
            if let Some((x0, y0, ww, hh)) = window {
                for y in y0..y0 + hh {
                    let row: String = (x0..x0 + ww)
                        .map(|x| match g.tile((x, y)) {
                            escape_engine::model::Tile::Outside => ' ',
                            escape_engine::model::Tile::Wall => '#',
                            escape_engine::model::Tile::Floor => '.',
                            escape_engine::model::Tile::Spawn(_) => 'S',
                            escape_engine::model::Tile::Exit => 'E',
                            escape_engine::model::Tile::Unknown => '?',
                        })
                        .collect();
                    println!("{y:4} {row}");
                }
            }
        }
        _ => usage(),
    }
}
