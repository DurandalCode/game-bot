//! One match for the strategy optimizer: ranked strategy seats, optional
//! strategy rivals, and a background population, on a generated map.
//! Prints one JSON object (see escape-bench/results/server-v2/interface.md).
//!
//!   arena --lineup customs2,customs21 --map-seed 7 --rival-seed 3 \
//!         --teams 250 --population server-v2 --rotation 1
//!   arena --config match.json
//!
//! Strategies see only their own observation (`obs::observe`), the same
//! /api/arena shape the server sends; they never get the World.
#[path = "server_profile/crowd.rs"]
mod crowd;
#[path = "arena/cargo.rs"]
mod cargo;
use escape_bench::{
    api::Command,
    engine::{TeamCmd, World},
    lineup::Bot,
    map::generate,
    model::{Fate, Rng},
    obs::observe,
    params::Params,
    rivals::{Population, Profile},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    /// engine profile (escape-engine `Params::profile`)
    engine: String,
    map_seed: u64,
    /// seed of the background population's behaviour; default map_seed
    rival_seed: Option<u64>,
    /// seed of the engine's own randomness (spawn zones, teleports); default map_seed
    world_seed: Option<u64>,
    /// side of the square map; default from the engine profile
    size: Option<i32>,
    /// all teams on the map, seats and rivals together
    teams: usize,
    /// rivals: a `rivals::Profile` name or JSON file, or "crowd" (the old
    /// rim crowd of bin/server_profile, kept for comparison)
    population: String,
    /// crowd only: attack probability and band depth
    aggression: f64,
    crowd_depth: u32,
    /// ranked strategies (`lineup::NAMES`)
    lineup: Vec<String>,
    /// seats per strategy
    copies: usize,
    /// shift of the lineup over the seats (swaps start places between runs)
    rotation: usize,
    /// unranked strategy rivals, "name:count"
    field: Vec<String>,
    turns: Option<u32>,
    /// add every team's counters (rivals too) to the output
    dump_field: bool,
    /// write what seat 0 saw over the match (cells, walls, resources) to this
    /// file, for map statistics comparable with the server journal
    seen_dump: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            engine: "test-server-v2".into(),
            map_seed: 1,
            rival_seed: None,
            world_seed: None,
            size: None,
            teams: 250,
            population: "server-v2".into(),
            aggression: 0.3,
            crowd_depth: 30,
            lineup: vec!["customs2".into(), "customs21".into()],
            copies: 1,
            rotation: 0,
            field: vec![],
            turns: None,
            dump_field: false,
            seen_dump: None,
        }
    }
}

/// CONFIRMED on the training scoreboard (rounds 20–39, all 20 identical):
/// tournament points by place; places 7..=50 get 51 - place, later ones 0.
fn tournament_points(place: usize) -> u32 {
    match place {
        1 => 150,
        2 => 114,
        3 => 89,
        4 => 69,
        5 => 58,
        6 => 50,
        7..=50 => 51 - place as u32,
        _ => 0,
    }
}

fn parse_args() -> Config {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut c = Config::default();
    let mut i = 0;
    let val = |i: &mut usize| -> String {
        *i += 1;
        args.get(*i).cloned().unwrap_or_else(|| panic!("missing value for {}", args[*i - 1]))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let p = val(&mut i);
                c = serde_json::from_str(&std::fs::read_to_string(&p).expect("config")).expect("config JSON");
            }
            "--engine" => c.engine = val(&mut i),
            "--map-seed" => c.map_seed = val(&mut i).parse().unwrap(),
            "--rival-seed" => c.rival_seed = Some(val(&mut i).parse().unwrap()),
            "--world-seed" => c.world_seed = Some(val(&mut i).parse().unwrap()),
            "--size" => c.size = Some(val(&mut i).parse().unwrap()),
            "--teams" => c.teams = val(&mut i).parse().unwrap(),
            "--population" => c.population = val(&mut i),
            "--aggression" => c.aggression = val(&mut i).parse().unwrap(),
            "--crowd-depth" => c.crowd_depth = val(&mut i).parse().unwrap(),
            "--lineup" => c.lineup = val(&mut i).split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
            "--copies" => c.copies = val(&mut i).parse().unwrap(),
            "--rotation" => c.rotation = val(&mut i).parse().unwrap(),
            "--field" => c.field = val(&mut i).split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
            "--turns" => c.turns = Some(val(&mut i).parse().unwrap()),
            "--dump-field" => c.dump_field = true,
            "--seen-dump" => c.seen_dump = Some(val(&mut i)),
            "-h" | "--help" => {
                eprintln!("see escape-bench/results/server-v2/interface.md");
                std::process::exit(0);
            }
            other => panic!("unknown argument {other}"),
        }
        i += 1;
    }
    c
}

/// The engine profile, resized when `size` is given (radii keep the
/// test-server offsets: rooms 6 and ring 12 cells inside the wall radius).
fn params(c: &Config) -> Params {
    let mut p = Params::profile(&c.engine).unwrap_or_else(|| panic!("unknown engine profile {}", c.engine));
    if let Some(n) = c.size {
        assert!(n >= 61 && n % 2 == 1, "size must be odd and at least 61");
        p.map_size = n;
        p.map_radius = (n - 13) / 2;
        if p.spawn_rooms {
            p.spawn_ring = p.map_radius - 6;
            p.outer_ring = p.map_radius - 12;
        }
    }
    if let Some(t) = c.turns {
        p.turns = t;
    }
    p
}

#[derive(Default, Clone)]
struct SeatStats {
    invalid: u32,
    submitted: u32,
    rejected: u32,
    active_turns: u32,
    encounters: u32,
}

/// What the ranked seats see of their enemies, the same measures the
/// journal statistics take from our server frames
/// (results/server-v2/journal-stats): sightings, enemy hp and cooldown
/// shares, enemies standing still, and hp our mice lose to enemy hits.
#[derive(Default)]
struct View {
    frames: u64,
    sightings: u64,
    hp100: u64,
    hp_le50: u64,
    cooldown: u64,
    immune: u64,
    repeat: u64,
    still: u64,
    mouse_turns: u64,
    last: std::collections::HashMap<(usize, String), [i32; 2]>,
}

enum Field {
    Rivals(Population),
    Crowd(crowd::Crowd),
}

fn main() {
    let c = parse_args();
    let started = Instant::now();
    let p = params(&c);
    let world_seed = c.world_seed.unwrap_or(c.map_seed);
    let rival_seed = c.rival_seed.unwrap_or(c.map_seed);
    let g = generate(&p, &mut Rng::new(c.map_seed));
    let mut w = World::new(p.clone(), g.grid, world_seed ^ 0xA5A5, format!("m{}", c.map_seed));
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    for (q, it) in g.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1
    }
    w.traps = g.traps;
    w.balls = g.balls;
    let map_s = started.elapsed().as_secs_f64();

    // seats: the lineup repeated `copies` times, shifted by `rotation`
    let mut seats: Vec<String> = Vec::new();
    for _ in 0..c.copies.max(1) {
        seats.extend(c.lineup.iter().cloned());
    }
    let k = seats.len();
    let names: Vec<String> = (0..k).map(|i| seats[(i + c.rotation) % k].clone()).collect();
    let mut field_names: Vec<String> = Vec::new();
    // the population's elite layer plays as field strategies
    let profile = if c.population == "crowd" { None } else { Some(Profile::load(&c.population).unwrap_or_else(|e| panic!("{e}"))) };
    if let Some(p) = &profile {
        field_names.extend(p.elite(c.teams));
    }
    for f in &c.field {
        let (name, n) = f.split_once(':').unwrap_or((f.as_str(), "1"));
        for _ in 0..n.parse::<usize>().expect("field count") {
            field_names.push(name.to_string());
        }
    }
    let strategies = k + field_names.len();
    assert!(c.teams >= strategies, "teams ({}) must cover the {} strategy seats", c.teams, strategies);
    let mut bots: Vec<Bot> = names
        .iter()
        .chain(&field_names)
        .map(|n| Bot::by_name(n).unwrap_or_else(|| panic!("unknown strategy {n}")))
        .collect();
    for t in 0..c.teams {
        w.add_team(&format!("t{t}"), &format!("t{t}"));
    }
    let rival_teams: Vec<usize> = (strategies..c.teams).collect();
    let mut field = if c.population == "crowd" {
        Field::Crowd(crowd::Crowd::new(&w, c.crowd_depth, c.aggression, rival_seed ^ 0xC0FFEE))
    } else {
        Field::Rivals(Population::new(&w, &rival_teams, profile.clone().unwrap(), rival_seed ^ 0xC0FFEE))
    };
    // late joiners of the population enter on their turn
    let mut join_at = vec![0u32; c.teams];
    if let Field::Rivals(pop) = &field {
        for r in &pop.rivals {
            join_at[r.team] = r.join_at;
        }
    }
    for t in 0..c.teams {
        if join_at[t] == 0 && !w.spawn(t) {
            panic!("no free start zone for team {t}: the map has {} zones", w.grid.spawns.len());
        }
    }
    let initial_rooms = w.team_zone[..k].to_vec();
    w.refresh_vision();
    let mut stats = vec![SeatStats::default(); strategies];
    let mut view = View::default();
    let mut seen: [std::collections::HashSet<[i32; 2]>; 6] = Default::default();
    let mut traces: Vec<cargo::Trace> = (0..k).map(|_| cargo::Trace::default()).collect();
    let mut decide_s = 0.0;
    while w.turn < p.turns {
        let mut cmds: Vec<Option<TeamCmd>> = vec![None; c.teams];
        let t0 = Instant::now();
        for i in 0..strategies {
            let a = observe(&w, i);
            stats[i].active_turns += u32::from(!a.mice.is_empty());
            stats[i].encounters += u32::from(!a.enemy.is_empty());
            if i == 0 && c.seen_dump.is_some() {
                seen[0].extend(a.cells.iter().copied());
                seen[1].extend(a.walls.iter().copied());
                seen[2].extend(a.coins.iter().map(|q| q.position));
                seen[3].extend(a.cheese.iter().map(|q| q.position));
                seen[4].extend(a.traps.iter().map(|b| b.position));
                seen[5].extend(a.bags.iter().map(|b| b.position));
            }
            if i < k && !a.mice.is_empty() {
                view.frames += 1;
                view.mouse_turns += a.mice.len() as u64;
                for e in &a.enemy {
                    view.sightings += 1;
                    view.hp100 += u64::from(e.hp == 100);
                    view.hp_le50 += u64::from(e.hp <= 50);
                    view.cooldown += u64::from(e.dash_cooldown > 0);
                    view.immune += u64::from(e.immunity_turns > 0);
                    if let Some(prev) = view.last.get(&(i, e.id.clone())) {
                        view.repeat += 1;
                        view.still += u64::from(*prev == e.position);
                    }
                }
                view.last.retain(|(s, _), _| *s != i);
                for e in &a.enemy {
                    view.last.insert((i, e.id.clone()), e.position);
                }
            }
            let order = bots[i].decide(&a, p.turns - w.turn, p.map_size);
            if i < k && matches!(&bots[i], Bot::Tide(tide) if tide.exploring()) {
                traces[i].observe(&a, p.map_size);
                traces[i].before(&a, &w);
            }
            if !order.mice.is_empty() || order.recall {
                let (reply, cmd) = w.submit(i, &Command { mice: order.mice, recall: order.recall, ..Default::default() });
                stats[i].submitted += 1;
                stats[i].rejected += u32::from(!reply.errors.is_empty());
                stats[i].invalid += reply.errors.len() as u32;
                cmds[i] = cmd;
            }
        }
        decide_s += t0.elapsed().as_secs_f64();
        for t in strategies..c.teams {
            if join_at[t] > 0 && join_at[t] == w.turn && !w.teams[t].joined {
                w.spawn(t); // no free zone: the team stays out, as a full server would keep it
            }
        }
        match &mut field {
            Field::Rivals(pop) => pop.decide(&w, &mut cmds),
            Field::Crowd(cr) => cr.decide(&w, &rival_teams, &mut cmds),
        }
        let event_start = w.events.len();
        w.step(&cmds);
        for event in &w.events[event_start..] {
            if event.kind == "ball" && event.team < k {
                traces[event.team].impact(event, &w);
            }
        }
        for (i, s) in stats.iter_mut().enumerate() {
            if cmds[i].is_some() && w.teams[i].last_moves.iter().any(|r| r.reason == "invalid") {
                s.rejected += 1;
            }
            s.invalid += w.teams[i].last_moves.iter().filter(|r| r.reason == "invalid").count() as u32;
        }
    }
    w.finish();

    // places among all teams on the map (competition ranking by score)
    let place = |t: usize| 1 + w.teams.iter().filter(|o| o.score > w.teams[t].score).count();
    let counters = |t: usize| {
        let x = &w.teams[t];
        json!({
            "score": x.score, "kills": x.kills, "deaths": x.lost - x.recalled, "recalled": x.recalled,
            "lost": x.lost, "penalties": x.penalties, "coins_delivered": x.coins_delivered,
            "evacuated": x.evacuated, "distance": x.distance, "attacks": x.attacks,
            "successful_hits": x.hits, "damage_dealt": x.damage_dealt, "damage_received": x.damage_received,
            "damage_other": x.damage_other, "trap_hits": x.trap_hits, "ball_hits": x.ball_hits,
            "ball_deaths": x.ball_deaths, "expeditions": x.expedition,
            "rank": place(t), "tournament_points": tournament_points(place(t)),
        })
    };
    // Post-match only. A team's spawn turn identifies one expedition.
    let mut cargo = vec![std::collections::BTreeMap::<u32, Vec<u32>>::new(); k];
    let mut first_delivery = vec![None; k];
    for (index, mouse) in w.mice.iter().enumerate() {
        if mouse.team < k && mouse.coins > 0 && w.fate(index) == Fate::Evacuated {
            cargo[mouse.team].entry(mouse.spawned_at).or_default().push(mouse.coins);
        }
    }
    for event in &w.events {
        if event.team < k && event.kind == "evacuate" && event.value > p.score_per_mouse {
            first_delivery[event.team].get_or_insert(event.turn + 1);
        }
    }
    let seat_json: Vec<Value> = (0..k)
        .map(|i| {
            let mut v = counters(i);
            if let Bot::Switch24(bot) = &bots[i] {
                v["probes"] = json!({"attempts":bot.attempts(), "committed":bot.attempts(), "returned":0});
            }
            if let Bot::Tide(bot) = &bots[i] {
                if let Some(stats) = bot.guide_stats() {
                    v["guidance"] = json!(stats);
                }
                v["courier_loads"] = json!(traces[i].finish(&w, i));
                v["probes"] = json!({"attempts":bot.attempts(), "committed":bot.attempts(), "returned":0});
            }
            if let Bot::Economist(bot) = &bots[i] {
                if let Some([attempts, committed, returned]) = bot.probe_counts() {
                    v["probes"] = json!({"attempts":attempts, "committed":committed, "returned":returned});
                }
            }
            if let Bot::Convoy(bot) = &bots[i] {
                if let Some([attempts, committed, returned]) = bot.probe_counts() {
                    v["probes"] = json!({"attempts":attempts, "committed":committed, "returned":returned});
                }
            }
            v["seat"] = json!(i);
            v["strategy"] = json!(names[i]);
            v["submitted_orders"] = json!(stats[i].submitted);
            v["invalid_orders"] = json!(stats[i].rejected);
            v["invalid_commands"] = json!(stats[i].invalid);
            v["first_delivery_turn"] = json!(first_delivery[i]);
            v["cargo_by_expedition"] = json!(cargo[i]);
            v["initial_room"] = json!(initial_rooms[i]);
            v["active_turns"] = json!(stats[i].active_turns);
            v["encounters"] = json!(stats[i].encounters);
            v
        })
        .collect();
    let field_json: Vec<Value> = (k..strategies)
        .map(|i| {
            let mut v = counters(i);
            v["team"] = json!(i);
            v["strategy"] = json!(field_names[i - k]);
            v
        })
        .collect();
    // distribution of the rivals' counters, for calibration against the scoreboard
    let q = |key: &str| -> Value {
        let mut xs: Vec<f64> = rival_teams.iter().map(|&t| counters(t)[key].as_f64().unwrap_or(0.0)).collect();
        xs.sort_by(f64::total_cmp);
        if xs.is_empty() {
            return Value::Null;
        }
        let at = |p: f64| xs[((p * (xs.len() - 1) as f64).round()) as usize];
        json!({"mean": xs.iter().sum::<f64>() / xs.len() as f64, "q10": at(0.1), "q25": at(0.25), "q50": at(0.5), "q75": at(0.75), "q90": at(0.9), "q97": at(0.97), "max": at(1.0)})
    };
    let mut rivals_json = json!({
        "teams": rival_teams.len(),
        "kills": q("kills"), "deaths": q("deaths"), "distance": q("distance"), "score": q("score"),
        "trap_hits": q("trap_hits"), "ball_deaths": q("ball_deaths"), "evacuated": q("evacuated"),
        "coins_delivered": q("coins_delivered"),
    });
    if let Field::Rivals(pop) = &field {
        let mut by_kind: std::collections::BTreeMap<String, (usize, f64, f64, f64, f64)> = Default::default();
        for r in &pop.rivals {
            let x = &w.teams[r.team];
            let e = by_kind.entry(format!("{:?}", r.kind)).or_default();
            e.0 += 1;
            e.1 += x.kills as f64;
            e.2 += (x.lost - x.recalled) as f64;
            e.3 += x.score as f64;
            e.4 += x.evacuated as f64;
        }
        rivals_json["by_archetype"] = by_kind
            .into_iter()
            .map(|(k, (n, ki, d, s, ev))| (k, json!({"teams": n, "kills": ki / n as f64, "deaths": d / n as f64, "score": s / n as f64, "evacuated": ev / n as f64})))
            .collect::<serde_json::Map<_, _>>()
            .into();
    }
    let seat_damage: i64 = (0..k).map(|i| w.teams[i].damage_received).sum();
    let per = |x: u64, n: u64| if n == 0 { Value::Null } else { json!(x as f64 / n as f64) };
    let view_json = json!({
        "enemies_per_frame": per(view.sightings, view.frames),
        "hp100_share": per(view.hp100, view.sightings),
        "hp_le50_share": per(view.hp_le50, view.sightings),
        "cooldown_share": per(view.cooldown, view.sightings),
        "immune_share": per(view.immune, view.sightings),
        "still_share": per(view.still, view.repeat),
        "enemy_hp_lost_per_100_mouse_turns": per(seat_damage as u64 * 100, view.mouse_turns),
    });
    let mut out = json!({
        "view": view_json,
        "squad_size": p.squad_size, "immunity_turns": p.immunity_turns, "recall_threshold": p.recall_threshold,
        "config": c, "engine": c.engine, "size": p.map_size, "turns": p.turns, "spawn_zones": w.grid.spawns.len(),
        "seats": seat_json, "field": field_json, "rivals": rivals_json,
        "unreliable": {
            "encounters": "turns with at least one enemy in the team's own view; the server has no such counter",
            "damage_received": "hp lost to enemy hits only; traps, balls and the spawn delay are in damage_other",
            "rank": "competition ranking by score among all teams of this match; server tie-breaking is unknown",
            "trap_hits": "static traps and balls that fired on own mice; the scoreboard's trapHits definition is not documented",
        },
        "simulation_time": {"total_s": started.elapsed().as_secs_f64(), "map_s": map_s, "strategies_s": decide_s},
    });
    if let Some(path) = &c.seen_dump {
        let list = |s: &std::collections::HashSet<[i32; 2]>| s.iter().copied().collect::<Vec<_>>();
        let v = json!({"size": p.map_size, "cells": list(&seen[0]), "walls": list(&seen[1]), "coins": list(&seen[2]),
            "cheese": list(&seen[3]), "traps": list(&seen[4]), "bags": list(&seen[5])});
        std::fs::write(path, v.to_string()).expect("seen dump");
    }
    if c.dump_field {
        out["all_teams"] = (0..c.teams).map(counters).collect::<Vec<_>>().into();
    }
    println!("{out}");
}
