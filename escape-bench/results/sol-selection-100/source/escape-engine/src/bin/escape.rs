use escape_engine::bots::Policy;
use escape_engine::params::Params;
use escape_engine::{runner, shadow};
use rayon::prelude::*;
use std::io::Read;

fn usage() -> ! {
    eprintln!(
        "usage:
  escape shadow [--params P.json] JOURNAL.jsonl[.gz]...   replay accepted turns, compare per mouse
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
            s if s.starts_with("--") => usage(),
            s => files.push(s.to_string()),
        }
        i += 1;
    }
    let mut p = Params::load(params_path.as_deref()).expect("params");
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
                let frames = shadow::read_frames(&text);
                let rep = shadow::replay(&frames, &p);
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
        _ => usage(),
    }
}
