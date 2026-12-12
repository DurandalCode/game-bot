//! Paired contact stress test. Same starting slot and opponents per seed.
use escape_bench::pack::{regroup, Patrol};
use escape_bench::{
    api::Command,
    engine::{TeamCmd, World},
    hunt::engage,
    map::generate,
    model::Rng,
    obs::observe,
    params::Params,
    surveyor,
};
use serde_json::json;
fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u64 = args.next().unwrap().parse().unwrap();
    let policy = args.next().unwrap();
    assert!(matches!(
        policy.as_str(),
        "surveyor" | "finish" | "hunt" | "cycle" | "patrol" | "pack"
    ));
    let fighters: usize = args.next().unwrap_or("5".into()).parse().unwrap();
    let roam = args.next().is_some_and(|s| {
        assert_eq!(s, "roam");
        true
    });
    const N: usize = 10;
    assert!(fighters < N);
    let p = Params {
        turns: 900,
        squad_size: 5,
        map_radius: 410,
        spawn_zones: 300,
        coin_piles: 150,
        cheese_piles: 250,
        items_each: 0,
        hatches: 500,
        teleports: 250,
        balls: 50,
        ..Default::default()
    };
    let mut g = generate(&p, &mut Rng::new(seed));
    // Keep the other spawn tiles (and their movement restrictions) intact.
    let offset = (seed as usize % p.spawn_zones) * 73 % p.spawn_zones;
    g.grid.spawns.rotate_left(offset);
    g.grid.spawns.truncate(N);
    let mut w = World::new(p.clone(), g.grid, seed ^ 42341, format!("contact-{seed}"));
    w.coins.extend(g.coins.into_iter().map(|(q, _)| (q, 1)));
    w.cheese.extend(g.cheese);
    w.traps = g.traps;
    w.balls = g.balls;
    let mut patrols = Vec::new();
    for i in 0..N {
        let t = w.add_team(&format!("t{i}"), "player");
        assert!(w.spawn(t));
        patrols.push(Patrol::default());
    }
    w.refresh_vision();
    let mut base = surveyor::Policy::default();
    let (mut live, mut seen, mut dashes, mut invalid, mut recalls) = (0, 0, 0, 0, 0);
    let mut closest = f64::INFINITY;
    while w.turn < p.turns {
        let mut cmds = Vec::new();
        for (i, patrol) in patrols.iter_mut().enumerate() {
            let a = observe(&w, i);
            let mut c = if i == 0 && policy == "pack" {
                patrol.decide(&a, p.turns - w.turn)
            } else if i == 0 && policy != "patrol" {
                base.decide(&a, p.turns - w.turn)
            } else {
                patrol.patrol(&a, i != 0 && roam)
            };
            if i == 0 {
                live += usize::from(!a.mice.is_empty());
                seen += usize::from(!a.enemy.is_empty());
                for m in &a.mice {
                    closest = closest.min(w.grid.dist_c((m.position[0], m.position[1])))
                }
                if !matches!(policy.as_str(), "surveyor" | "pack") {
                    engage(&a, &mut c, policy == "finish");
                }
                if policy == "cycle" && regroup(&a, &c) {
                    c = TeamCmd {
                        recall: true,
                        ..Default::default()
                    };
                }
                dashes += c.mice.iter().filter(|m| m.target.is_some()).count();
                recalls += usize::from(c.recall);
            } else {
                if i <= fighters {
                    engage(&a, &mut c, false);
                }
                if regroup(&a, &c) {
                    c = TeamCmd {
                        recall: true,
                        ..Default::default()
                    };
                }
            }
            if c.mice.is_empty() && !c.recall {
                cmds.push(None)
            } else {
                let (reply, cmd) = w.submit(
                    i,
                    &Command {
                        mice: c.mice,
                        recall: c.recall,
                        ..Default::default()
                    },
                );
                assert!(reply.errors.is_empty(), "{reply:?}");
                cmds.push(cmd)
            }
        }
        w.step(&cmds);
        invalid += w.teams[0]
            .last_moves
            .iter()
            .filter(|r| r.reason == "invalid")
            .count();
    }
    w.finish();
    let t = &w.teams[0];
    println!(
        "{}",
        json!({"roam":roam,"seed":seed,"policy":policy,"fighters":fighters,"live":live,"seen":seen,"dashes":dashes,"invalid":invalid,"recalls":recalls,"score":t.score,"kills":t.kills,"lost":t.lost,"penalties":t.penalties,"distance":t.distance,"min_center":closest.round(),"evac":t.evacuated,"coins":t.coins_delivered})
    );
}
