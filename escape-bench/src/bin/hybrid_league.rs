//! Five competing policies share a field. Crowd members are never ranked.
#[path = "server_profile/crowd.rs"]
mod crowd;
use escape_bench::{
    api::{Arena, Command},
    customs_genome::Genome,
    customs_v2::{CustomsV2, Variant},
    engine::{TeamCmd, World},
    hybrid::{Hybrid, Mode, MODES},
    map::generate,
    model::Rng,
    navigator::tactics::{Customs, HitAndLoot},
    obs::observe,
    params::Params,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

enum Player {
    Hybrid(Mode, Box<Hybrid>),
    Customs(Box<Customs>),
    HitAndLoot(Box<HitAndLoot>),
    Checkpoint(Variant, Box<CustomsV2>),
}

impl Player {
    fn new(mode: Mode, customs: bool) -> Self {
        match (customs, mode) {
            (true, Mode::Adaptive) => Self::Customs(Box::default()),
            (true, Mode::Rush) => Self::HitAndLoot(Box::default()),
            _ => Self::Hybrid(mode, Box::default()),
        }
    }

    fn pvp(mode: Mode, swap: bool) -> Self {
        match (mode, swap) {
            (Mode::Ring, false) | (Mode::Rush, true) => Self::Hybrid(Mode::Ring, Box::default()),
            (Mode::Rush, false) | (Mode::Ring, true) => {
                Self::Checkpoint(Variant::Customs2, Box::default())
            }
            (Mode::Split, _) => Self::Checkpoint(Variant::Pursuit, Box::default()),
            (Mode::Adaptive, _) => Self::Checkpoint(Variant::Traffic, Box::default()),
            _ => Self::new(mode, false),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Hybrid(mode, _) => format!("{mode:?}"),
            Self::Customs(_) => "Customs".into(),
            Self::Checkpoint(variant, _) => format!("{variant:?}"),
            Self::HitAndLoot(_) => "HitAndLoot".into(),
        }
    }

    fn decide(&mut self, a: &Arena, remaining: u32, side: i32) -> TeamCmd {
        match self {
            Self::Hybrid(mode, bot) => bot.decide(a, remaining, side, *mode),
            Self::Customs(bot) => bot.decide(a, remaining),
            Self::Checkpoint(variant, bot) => bot.run(a, Some([side; 2]), *variant),
            Self::HitAndLoot(bot) => bot.decide(a, remaining),
        }
    }
}

#[derive(Default)]
struct Metrics {
    live: usize,
    seen: usize,
    dashes: usize,
    invalid: usize,
    closest: i32,
    loaded: usize,
    recalls: usize,
    peak: u32,
    attacks: HashMap<String, (u32, String)>,
    repeat_kills: usize,
    handoffs: usize,
    touched: HashSet<String>,
}

const STUDY: [Variant; 5] = [
    Variant::Customs2,
    Variant::Core21,
    Variant::Lead21,
    Variant::Guard21,
    Variant::Customs21,
];
const PAIR: [Variant; 2] = [Variant::Customs2, Variant::Customs21];

// Keep the control, the best challenger, two crosses and one local mutation.
// The caller ranks parents on matched seats and supplies them best first.
fn breed([a, b]: [Genome; 2], seed: u64) -> [Genome; 5] {
    let mut rng = Rng::new(seed);
    let mut next = [Genome::default(), a, b, b, b];
    assert_ne!(a, Genome::default());
    for (i, changes) in [(2, 2), (3, 4), (4, 1)] {
        loop {
            let child = a.breed(if i == 4 { a } else { b }, &mut rng, changes);
            if !next[..i].contains(&child) {
                next[i] = child;
                break;
            }
        }
    }
    next
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    match args[1].as_str() {
        "founders" => {
            println!("{}", serde_json::to_string(&Genome::founders()).unwrap());
            return;
        }
        "breed" => {
            let parents = serde_json::from_reader(std::io::stdin().lock()).unwrap();
            let next = breed(parents, args[2].parse().unwrap());
            println!("{}", serde_json::to_string(&next).unwrap());
            return;
        }
        _ => {}
    }
    let seed: u64 = args[1].parse().unwrap();
    let aggression: f64 = std::env::args().nth(2).map_or(0.3, |v| v.parse().unwrap());
    assert!((0.0..=1.0).contains(&aggression));
    let series = std::env::args().nth(3);
    let survey = series.as_deref() == Some("survey");
    let customs = series.as_deref() == Some("customs");
    let trial = series.as_deref().and_then(|s| {
        let (kind, rotation) = s.split_once(':')?;
        let lineup: &[Variant] = match kind {
            "v21" => &STUDY,
            "pair21" => &PAIR,
            _ => return None,
        };
        let rotation: usize = rotation.parse().expect("expected rotation index");
        assert!(rotation < lineup.len());
        Some((lineup, rotation))
    });
    let evolution = series
        .as_deref()
        .and_then(|s| s.strip_prefix("genome:"))
        .map(|r| {
            let rotation: usize = r.parse().expect("expected rotation index");
            let genes: [Genome; 5] = serde_json::from_reader(std::io::stdin().lock()).unwrap();
            assert!(rotation < genes.len());
            assert_eq!(genes[0], Genome::default(), "slot 0 is the frozen control");
            (genes, rotation)
        });
    let pvp = evolution.is_some()
        || trial.is_some()
        || matches!(series.as_deref(), Some("pvp" | "pvp-swap"));
    let swap = series.as_deref() == Some("pvp-swap");
    let modes = if survey {
        [
            Mode::Pack,
            Mode::Ring,
            Mode::Split,
            Mode::Research,
            Mode::Burst,
        ]
    } else {
        MODES
    };
    let profile = args.get(4).map(String::as_str).unwrap_or_else(|| {
        if evolution.is_some() {
            escape_bench::params::CURRENT_BALANCE
        } else {
            "test-server"
        }
    });
    let p = Params::profile(profile).expect("unknown simulation profile");
    let started = Instant::now();
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), g.grid, seed ^ 0xA5A5, format!("m{seed}"));
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    for (q, it) in g.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1
    }
    w.traps = g.traps;
    w.balls = g.balls;
    const N: usize = 101;
    const K: usize = 20;
    let mut coverage: Vec<HashSet<[i32; 2]>> = vec![HashSet::new(); K];
    let mut players: Vec<_> = (0..K)
        .map(|i| {
            (
                {
                    let mode = modes[(i + seed as usize) % modes.len()];
                    if let Some((genes, rotation)) = &evolution {
                        let slot = (i + rotation) % genes.len();
                        Player::Checkpoint(
                            Variant::Customs21,
                            Box::new(CustomsV2::with_genome(genes[slot])),
                        )
                    } else if let Some((lineup, rotation)) = trial {
                        Player::Checkpoint(lineup[(i + rotation) % lineup.len()], Box::default())
                    } else if pvp {
                        Player::pvp(mode, swap)
                    } else {
                        Player::new(mode, customs)
                    }
                },
                Metrics {
                    closest: i32::MAX,
                    ..Default::default()
                },
            )
        })
        .collect();
    for t in 0..N {
        let id = w.add_team(&format!("t{t}"), "team");
        assert!(w.spawn(id));
    }
    w.refresh_vision();
    let mut crowd = crowd::Crowd::new(&w, 30, aggression, seed ^ 0xC0FFEE);
    let rivals: Vec<_> = (K..N).collect();
    while w.turn < p.turns {
        let mut cmds = vec![None; N];
        for (i, (bot, metrics)) in players.iter_mut().enumerate() {
            let a = observe(&w, i);
            coverage[i].extend(a.cells.iter().chain(&a.walls).copied());
            metrics.live += usize::from(!a.mice.is_empty());
            metrics.seen += usize::from(!a.enemy.is_empty());
            for m in &a.mice {
                let distance = w.grid.dist_c((m.position[0], m.position[1]));
                metrics.closest = metrics.closest.min(distance.round() as i32);
                metrics.loaded += usize::from(m.pocket.coins > 0);
                metrics.peak = metrics.peak.max(m.pocket.coins);
            }
            let c = bot.decide(&a, p.turns - w.turn, p.map_size);
            metrics.dashes += c.mice.iter().filter(|m| m.target.is_some()).count();
            metrics.recalls += usize::from(c.recall);
            assert!(!c.recall || (1..=2).contains(&a.mice.len()));
            if !c.mice.is_empty() || c.recall {
                let (reply, cmd) = w.submit(
                    i,
                    &Command {
                        mice: c.mice,
                        recall: c.recall,
                        ..Default::default()
                    },
                );
                metrics.invalid += reply.errors.len();
                cmds[i] = cmd;
            }
        }
        crowd.decide(&w, &rivals, &mut cmds);
        let event_start = w.events.len();
        w.step(&cmds);
        // Only the evaluator sees outcomes. Record kills preceded by another
        // dash order against the same mouse during the preceding four turns.
        if pvp {
            for event in &w.events[event_start..] {
                if event.kind != "death" || !(0..K as i64).contains(&event.value) {
                    continue;
                }
                let i = event.value as usize;
                let stats = &mut players[i].1;
                if let Some((turn, last)) = stats.attacks.get(&event.mouse) {
                    if w.turn - *turn <= 4 {
                        stats.repeat_kills += 1;
                        if let Some(c) = &cmds[i] {
                            stats.handoffs +=
                                usize::from(c.mice.iter().any(|m| {
                                    m.target.as_ref() == Some(&event.mouse) && m.id != *last
                                }));
                        }
                    }
                }
            }
            for (i, c) in cmds[..K].iter().enumerate() {
                let Some(c) = c else { continue };
                for m in &c.mice {
                    if let Some(id) = &m.target {
                        let stats = &mut players[i].1;
                        stats.attacks.insert(id.clone(), (w.turn, m.id.clone()));
                        stats.touched.insert(id.clone());
                    }
                }
            }
        }
        for (i, t) in w.teams[..K].iter().enumerate() {
            players[i].1.invalid += t
                .last_moves
                .iter()
                .filter(|r| r.reason == "invalid")
                .count();
        }
    }
    w.finish();
    let results: Vec<_> = players
        .iter()
        .enumerate()
        .map(|(i, (bot, m))| {
            let t = &w.teams[i];
            let policy = match &evolution {
                Some((genes, rotation)) => format!("g{}", (i + rotation) % genes.len()),
                None => bot.label(),
            };
            json!({
                "policy":policy, "seat":i, "mapped":coverage[i].len(),
                "inner": coverage[i].iter().filter(|q| w.grid.dist_c((q[0], q[1])) < 380.0).count(),
                "score":t.score, "repeat_kills":m.repeat_kills,"handoffs":m.handoffs,"targets":m.touched.len(),
                "kills":t.kills, "lost":t.lost, "penalties":t.penalties,
                "evac":t.evacuated, "coins":t.coins_delivered, "distance":t.distance,
                "live":m.live, "seen":m.seen, "dashes":m.dashes, "invalid":m.invalid,
                "closest":m.closest, "loaded":m.loaded, "recalls":m.recalls, "peak":m.peak
            })
        })
        .collect();
    println!(
        "{}",
        json!({
            "squad_size":p.squad_size, "immunity_turns":p.immunity_turns, "recall_threshold":p.recall_threshold,
            "profile":profile, "genomes":evolution.as_ref().map(|(genes,_)| genes),
            "seed":seed,"series":series, "teams":N, "turns":p.turns, "size":p.map_size,
            "aggression":aggression, "elapsed":started.elapsed().as_secs_f64(), "players":results
        })
    );
}

#[test]
fn customs_series_replaces_only_the_two_courier_slots() {
    assert_eq!(
        MODES.map(|mode| Player::new(mode, true).label()),
        ["Pack", "Ring", "Split", "Customs", "HitAndLoot"]
    );
    assert_eq!(
        MODES.map(|mode| Player::new(mode, false).label()),
        ["Pack", "Ring", "Split", "Adaptive", "Rush"]
    );
}

#[test]
fn paired_pvp_only_swaps_ring_and_customs2() {
    assert_eq!(
        MODES.map(|mode| Player::pvp(mode, false).label()),
        ["Pack", "Ring", "Pursuit", "Traffic", "Customs2"]
    );
    assert_eq!(
        MODES.map(|mode| Player::pvp(mode, true).label()),
        ["Pack", "Customs2", "Pursuit", "Traffic", "Ring"]
    );
}

#[test]
fn evolution_keeps_control_and_elite_unchanged() {
    let [base, a, b, _, _] = Genome::founders();
    let next = breed([a, b], 321);
    assert_eq!(next, breed([a, b], 321));
    assert_eq!(next[..2], [base, a]);
    for (i, child) in next.iter().enumerate() {
        assert!(!next[..i].contains(child));
    }
}
