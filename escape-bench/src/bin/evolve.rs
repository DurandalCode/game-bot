use escape_bench::{
    adapter::{command, Session},
    api::{Arena, MouseCmd},
    engine::{TeamCmd, World},
    expedition::{Expedition, Profile},
    map::generate,
    model::Rng,
    obs::observe,
    params::Params,
};
use escape_strategy::{layer::WorldModel, pairs};
use std::collections::BTreeSet;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let seed: u64 = args[0].parse().unwrap();
    let swap = args[1] == "1";
    let parse = |s: &str| -> Option<Profile> {
        if s == "pairs" {
            None
        } else {
            Some(
                s.split(',')
                    .map(|x| x.parse::<i32>().unwrap())
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap(),
            )
        }
    };
    let slots = if swap {
        [&args[3], &args[2]]
    } else {
        [&args[2], &args[3]]
    };
    let configs = [
        parse(slots[0]),
        parse(slots[1]),
        Some([0, 0, 9, 3, 14, 0]),
        Some([2, 55, 7, 3, 10, 0]),
    ];
    let wall = std::time::Instant::now();
    let mut times: Vec<[u64; 7]> = vec![];
    let p = Params::default();
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), g.grid, seed ^ 42341, format!("evo-{seed}"));
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    w.traps = g.traps;
    w.balls = g.balls;
    for (q, it) in g.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
    }
    let mut players = vec![];
    for i in 0..4 {
        let t = w.add_team(&format!("t{i}"), "league");
        assert!(w.spawn(t));
        players.push((
            Session::default(),
            WorldModel::default(),
            Expedition::default(),
            None,
            BTreeSet::new(),
            0usize,
        ));
    }
    w.refresh_vision();
    while w.turn < p.turns {
        let tick = std::time::Instant::now();
        let mut ts = [0u64; 7];
        let mut cmds = vec![];
        for (i, (sess, wm, fast, _, seen, _)) in players.iter_mut().enumerate() {
            let clock = std::time::Instant::now();
            let a = observe(&w, i);
            ts[1] += clock.elapsed().as_micros() as u64;
            if i < 2 {
                seen.extend(a.cells.iter().copied());
            }
            let clock = std::time::Instant::now();
            let mut c = if let Some(cfg) = configs[i] {
                fast.decide(&a, cfg, p.turns - w.turn)
            } else {
                let f = sess.frame(&a, (p.turns - w.turn) as i32, w.teams[i].score as i32);
                command(wm.step(f, pairs::analyze).unwrap().orders)
            };
            if i == 3 {
                raid(&a, &mut c);
            }
            ts[3 + i] = clock.elapsed().as_micros() as u64;
            cmds.push(Some(c));
        }
        let clock = std::time::Instant::now();
        w.step(&cmds);
        ts[2] = clock.elapsed().as_micros() as u64;
        for (i, t) in w.teams.iter().enumerate() {
            if t.evacuated > 0 {
                players[i].3.get_or_insert(w.turn - 1);
            }
            players[i].5 += t
                .last_moves
                .iter()
                .filter(|r| r.reason == "invalid")
                .count();
        }
        ts[0] = tick.elapsed().as_micros() as u64;
        times.push(ts);
    }
    w.finish();
    if let Some(dir) = std::env::var_os("EVOLVE_TIMING_DIR").or_else(|| {
        let p = std::path::Path::new("results/evolution/timing");
        p.is_dir().then(|| p.as_os_str().to_owned())
    }) {
        let obj = serde_json::json!({"seed":seed,"swap":swap,"profiles":slots,"elapsed_ms":wall.elapsed().as_millis(),"turn_us":times});
        std::fs::write(
            std::path::PathBuf::from(dir).join(format!("{seed}-{swap}.json")),
            obj.to_string(),
        )
        .unwrap();
    }
    for i in 0..2 {
        let t = &w.teams[i];
        let (_, _, _, first, seen, invalid) = &players[i];
        println!(
            "{},{},{},{},{},{},{},{},{},{}",
            if (i == 1) ^ swap {
                "challenger"
            } else {
                "incumbent"
            },
            t.score,
            t.coins_delivered,
            t.evacuated,
            t.lost,
            t.kills,
            first.map_or(-1, i64::from),
            seen.len(),
            invalid,
            1 + w
                .teams
                .iter()
                .filter(|o| (
                    o.score,
                    o.kills,
                    std::cmp::Reverse(o.lost),
                    std::cmp::Reverse(o.distance)
                ) > (
                    t.score,
                    t.kills,
                    std::cmp::Reverse(t.lost),
                    std::cmp::Reverse(t.distance)
                ))
                .count()
        );
    }
}
// Fixed opportunistic rival uses only personal sight and unobstructed straight-line dashes.
fn raid(a: &Arena, c: &mut TeamCmd) {
    for m in &a.mice {
        if m.dash_cooldown != 0 {
            continue;
        }
        let [dx, dy] = match m.facing.as_str() {
            "right" => [1, 0],
            "up" => [0, -1],
            "left" => [-1, 0],
            _ => [0, 1],
        };
        let mut path = vec![];
        for k in 1..=9 {
            let q = [m.position[0] + k * dx, m.position[1] + k * dy];
            if !a.cells.contains(&q) {
                break;
            }
            path.push(q);
            if let Some(e) = a.enemy.iter().find(|e| {
                e.position == q
                    && e.immunity_turns == 0
                    && e.seen_by.as_ref().is_some_and(|ids| ids.contains(&m.id))
            }) {
                c.mice.retain(|v| v.id != m.id);
                c.mice.push(MouseCmd {
                    id: m.id.clone(),
                    path: Some(path),
                    target: Some(e.id.clone()),
                    ..Default::default()
                });
                break;
            }
        }
    }
}
