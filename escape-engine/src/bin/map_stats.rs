//! Statistics of generated maps by band, in the definitions of
//! escape-bench/results/server-v2/journal-stats/journal_stats.py, so they can
//! be set beside what our mice saw on the server.
//!
//!   map_stats PROFILE SEED [SEED...]
//!
//! Bands by distance r from the centre ((w-1)/2) against half = w/2:
//! rim r >= 0.935 half, mid r >= 0.85 half, inner below. Resources are counted
//! as the server shows them: `traps` are balls only (hatches and teleports
//! are never shown), `bags` are item piles.
use escape_engine::{map::generate, model::Rng, model::Tile, params::Params};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const BANDS: [&str; 3] = ["rim", "mid", "inner"];

fn band(x: i32, y: i32, w: i32) -> usize {
    let c = (w - 1) as f64 / 2.0;
    let r = ((x as f64 - c).powi(2) + (y as f64 - c).powi(2)).sqrt();
    let half = w as f64 / 2.0;
    if r >= 0.935 * half {
        0
    } else if r >= 0.85 * half {
        1
    } else {
        2
    }
}

#[derive(Default)]
struct Acc {
    walk: u64,
    wall: u64,
    deg: [u64; 5],
    open2: (u64, u64),
    width: BTreeMap<i32, u64>,
    coins: u64,
    cheese: u64,
    balls: u64,
    bags: u64,
    hatches: u64,
    teleports: u64,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let p = Params::profile(&args[0]).expect("profile");
    let mut acc: Vec<Acc> = (0..3).map(|_| Acc::default()).collect();
    let seeds: Vec<u64> = args[1..].iter().map(|s| s.parse().unwrap()).collect();
    for &seed in &seeds {
        let m = generate(&p, &mut Rng::new(seed));
        let g = &m.grid;
        let w = g.w;
        // walkable for the statistics: floor and exit (start rooms excluded as
        // in the journal, whose rooms are separate)
        let walk = |x: i32, y: i32| matches!(g.tile((x, y)), Tile::Floor | Tile::Exit | Tile::Spawn(_));
        let wall = |x: i32, y: i32| matches!(g.tile((x, y)), Tile::Wall);
        let mut hrun = vec![0i32; (w * g.h) as usize];
        for y in 0..g.h {
            let mut x = 0;
            while x < w {
                if walk(x, y) && wall(x - 1, y) {
                    let s = x;
                    while walk(x, y) {
                        x += 1;
                    }
                    if wall(x, y) {
                        for z in s..x {
                            hrun[(y * w + z) as usize] = x - s;
                        }
                    }
                }
                x += 1;
            }
        }
        for x in 0..w {
            let mut y = 0;
            while y < g.h {
                if walk(x, y) && wall(x, y - 1) {
                    let s = y;
                    while walk(x, y) {
                        y += 1;
                    }
                    if wall(x, y) {
                        for z in s..y {
                            let hr = hrun[(z * w + x) as usize];
                            if hr > 0 {
                                *acc[band(x, z, w)].width.entry((y - s).min(hr).min(20)).or_default() += 1;
                            }
                        }
                    }
                }
                y += 1;
            }
        }
        for y in 0..g.h {
            for x in 0..w {
                let b = band(x, y, w);
                let t = g.tile((x, y));
                if t == Tile::Outside {
                    continue;
                }
                let a = &mut acc[b];
                if walk(x, y) {
                    a.walk += 1;
                    let n = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter(|d| walk(x + d.0, y + d.1)).count();
                    a.deg[n] += 1;
                    a.open2.1 += 1;
                    let open = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|d| walk(x + d.0, y + d.1))
                        || [(0, 0), (-1, 0), (0, 1), (-1, 1)].iter().all(|d| walk(x + d.0, y + d.1))
                        || [(0, 0), (1, 0), (0, -1), (1, -1)].iter().all(|d| walk(x + d.0, y + d.1))
                        || [(0, 0), (-1, 0), (0, -1), (-1, -1)].iter().all(|d| walk(x + d.0, y + d.1));
                    a.open2.0 += u64::from(open);
                } else if t == Tile::Wall {
                    a.wall += 1;
                }
            }
        }
        for (q, _) in &m.coins {
            acc[band(q.0, q.1, w)].coins += 1;
        }
        for (q, _) in &m.cheese {
            acc[band(q.0, q.1, w)].cheese += 1;
        }
        for (q, _) in &m.items {
            acc[band(q.0, q.1, w)].bags += 1;
        }
        for b in &m.balls {
            acc[band(b.pos.0, b.pos.1, w)].balls += 1;
        }
        for t in &m.traps {
            let a = &mut acc[band(t.pos.0, t.pos.1, w)];
            if t.kind == escape_engine::model::TrapKind::Hatch {
                a.hatches += 1;
            } else {
                a.teleports += 1;
            }
        }
    }
    let mut out = serde_json::Map::new();
    for (i, a) in acc.iter().enumerate() {
        let per10k = |n: u64| if a.walk == 0 { Value::Null } else { json!((n as f64 * 1e4 / a.walk as f64 * 1000.0).round() / 1000.0) };
        let degs: u64 = a.deg.iter().sum();
        out.insert(
            BANDS[i].into(),
            json!({
                "walkable_per_map": a.walk / seeds.len() as u64,
                "wall_share": a.wall as f64 / (a.wall + a.walk).max(1) as f64,
                "dead_end_share": a.deg[1] as f64 / degs.max(1) as f64,
                "corridor_share": a.deg[2] as f64 / degs.max(1) as f64,
                "junction_share": (a.deg[3] + a.deg[4]) as f64 / degs.max(1) as f64,
                "open2x2_share": a.open2.0 as f64 / a.open2.1.max(1) as f64,
                "cell_width": a.width,
                "per_10k_walkable": {"coins": per10k(a.coins), "cheese": per10k(a.cheese), "balls": per10k(a.balls),
                    "bags": per10k(a.bags), "hatches": per10k(a.hatches), "teleports": per10k(a.teleports)},
            }),
        );
    }
    println!("{}", serde_json::to_string_pretty(&Value::Object(out)).unwrap());
}
