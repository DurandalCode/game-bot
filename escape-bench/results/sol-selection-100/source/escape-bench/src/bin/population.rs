//! One budgeted full game; JSON to stdout. Only the match referee sees World.
use escape_bench::{
    adapter::{command, Session},
    api::{Arena, MouseCmd},
    engine::{TeamCmd, World},
    expedition::Expedition,
    map::generate,
    model::Rng,
    navigator::Navigator,
    obs::observe,
    params::Params,
};
use escape_strategy::{layer::WorldModel, ANALYZERS};
use serde_json::json;
use std::time::Instant;
fn quant(mut t: Vec<u64>) -> [u64; 4] {
    if t.is_empty() {
        return [0; 4];
    }
    t.sort_unstable();
    [
        t.iter().sum::<u64>() / t.len() as u64,
        t[(t.len() - 1) / 2],
        t[(t.len() * 95).div_ceil(100) - 1],
        t[(t.len() * 99).div_ceil(100) - 1],
    ]
}
type Alternative = Box<dyn FnMut(&Arena, u32, i64) -> TeamCmd>;
fn alternative(name: &str) -> Alternative {
    if let Some((_, analyzer)) = ANALYZERS.iter().copied().find(|&(key, _)| key == name) {
        let mut session = Session::default();
        let mut model = WorldModel::default();
        return Box::new(move |arena, remaining, score| {
            let frame = session.frame(arena, remaining as i32, score as i32);
            command(model.step(frame, analyzer).unwrap().orders)
        });
    }
    macro_rules! policy {
        ($t:ty) => {{
            let mut p = <$t>::default();
            Box::new(move |a: &Arena, n: u32, _: i64| p.decide(a, n)) as Alternative
        }};
    }
    match name {
        "navigator-v0" | "navigator-v1" | "v2" | "navigator-v3" | "navigator-v4" => {
            let mut p = Navigator::default();
            let variant = name.rsplit_once('v').unwrap().1.parse().unwrap();
            Box::new(move |a, n, _| p.decide_variant(a, [4, 1, 10, 3, 0, 6], n, variant))
        }
        "expedition" | "expedition-global" | "free-scout" | "raider" => {
            let profile = match name {
                "expedition" => [1, 60, 8, 3, 18, 0],
                "expedition-global" => [2, 25, 3, 3, 18, 0],
                "free-scout" => [0, 60, 16, 3, 18, 0],
                "raider" => [2, 55, 7, 3, 10, 0],
                _ => unreachable!(),
            };
            let aggressive = name == "raider";
            let mut policy = Expedition::default();
            Box::new(move |arena, remaining, _| {
                let mut cmd = policy.decide(arena, profile, remaining);
                if aggressive {
                    raid(arena, &mut cmd);
                }
                cmd
            })
        }
        "courier-trail" => policy!(escape_bench::navigator::tactics::CourierTrail),
        "exit-queue" => policy!(escape_bench::navigator::tactics::ExitQueue),
        "hit-and-loot" => policy!(escape_bench::navigator::tactics::HitAndLoot),
        "score-risk" => {
            let mut p = escape_bench::navigator::tactics::ScoreRisk::default();
            Box::new(move |a, n, score| p.decide(a, n, score))
        }
        "customs" => policy!(escape_bench::navigator::tactics::Customs),
        "teleport-scout" => policy!(escape_bench::navigator::tactics::TeleportScout),
        "relay" => policy!(escape_bench::relay::Policy),
        "surveyor" => policy!(escape_bench::surveyor::Policy),
        "adaptive" => policy!(escape_bench::adaptive::Policy),
        "opportunist" => policy!(escape_bench::opportunist::Policy),
        _ => panic!("unknown policy {name}"),
    }
}
#[derive(Default)]
struct Stats {
    events: [Option<u32>; 3],
    invalid: usize,
    invalid_sample: Vec<(u32, String, String)>,
    decisions: Vec<u64>,
}

impl Stats {
    fn reject(&mut self, turn: u32, id: &str, reason: &str) {
        self.invalid += 1;
        if self.invalid_sample.len() < 5 {
            self.invalid_sample
                .push((turn, id.to_owned(), reason.to_owned()));
        }
    }
}

// World consumes its original RNG draws. Replace each newborn opaque identifier
// before its first observation so neither round IDs nor mouse IDs encode the seed.
fn mask_new_ids(w: &mut World, seen: &mut usize, ids: &mut Rng) {
    for mouse in &mut w.mice[*seen..] {
        mouse.id = format!("{:016x}{:016x}", ids.next_u64(), ids.next_u64());
    }
    *seen = w.mice.len();
}

fn checked_command(
    arena: &Arena,
    mut cmd: TeamCmd,
    stats: &mut Stats,
    recall_threshold: usize,
) -> TeamCmd {
    if cmd.recall && (arena.mice.is_empty() || arena.mice.len() > recall_threshold) {
        stats.reject(arena.turn_no, "", "recall threshold");
        cmd.recall = false;
    }
    let mut ids = std::collections::BTreeSet::new();
    cmd.mice.retain(|c| {
        let reason = match arena.mice.iter().find(|m| m.id == c.id) {
            None => "unknown own mouse",
            Some(_) if !ids.insert(c.id.clone()) => "duplicate command",
            Some(_)
                if usize::from(
                    c.target.is_some() || c.path.as_ref().is_some_and(|p| !p.is_empty()),
                ) + usize::from(c.heal.is_some())
                    + usize::from(c.facing.is_some())
                    > 1 =>
            {
                "multiple actions"
            }
            Some(m) if c.boost && (c.target.is_none() || m.pocket.cheese < 1) => {
                "boost without a fueled dash"
            }
            Some(_) => return true,
        };
        stats.reject(arena.turn_no, &c.id, reason);
        false
    });
    cmd
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 9, "SEED ROTATION FIVE_ROTATING TWO_FIXED");
    let seed: u64 = args[0].parse().unwrap();
    let rotation: usize = args[1].parse().unwrap();
    assert!(rotation < 5);
    let mut names = args[2..].to_vec();
    names[..5].rotate_left(rotation);
    assert_eq!(
        names
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        7
    );

    let p = Params::default();
    let wall = Instant::now();
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), g.grid, seed ^ 42341, "local-round".into());
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    w.traps = g.traps;
    w.balls = g.balls;
    for (q, it) in g.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
    }
    let mut players: Vec<_> = names.iter().map(|name| alternative(name)).collect();
    let mut stats: Vec<_> = names.iter().map(|_| Stats::default()).collect();
    for (i, name) in names.iter().enumerate() {
        let t = w.add_team(&format!("t{i}"), name);
        assert!(w.spawn(t));
        assert_eq!(w.on_map(t).count(), p.squad_size);
    }
    let initial_zones = w.team_zone.clone();
    let (mut id_count, mut ids) = (0, Rng::new(0x56aa88437510ac4f));
    mask_new_ids(&mut w, &mut id_count, &mut ids);
    w.refresh_vision();
    let (mut ticks, mut judge, mut obs_us) = (Vec::new(), Vec::new(), Vec::new());
    while w.turn < p.turns {
        let tick = Instant::now();
        let mut cmds = Vec::new();
        let mut obs_time = 0;
        for (i, (policy, stat)) in players.iter_mut().zip(&mut stats).enumerate() {
            let tm = Instant::now();
            let arena = observe(&w, i);
            obs_time += tm.elapsed().as_micros() as u64;
            let center = [w.grid.center.0, w.grid.center.1]; // only the referee records it
            if arena.cells.contains(&center) {
                stat.events[0].get_or_insert(w.turn);
            }
            if arena
                .mice
                .iter()
                .any(|m| m.position[0].abs_diff(center[0]) + m.position[1].abs_diff(center[1]) <= 5)
            {
                stat.events[1].get_or_insert(w.turn);
            }
            let tm = Instant::now();
            let cmd = policy(&arena, p.turns - w.turn, w.teams[i].score);
            if !arena.mice.is_empty() {
                stat.decisions.push(tm.elapsed().as_micros() as u64);
            }
            cmds.push(Some(checked_command(&arena, cmd, stat, p.recall_threshold)));
        }
        obs_us.push(obs_time);
        let tm = Instant::now();
        w.step(&cmds);
        mask_new_ids(&mut w, &mut id_count, &mut ids);
        judge.push(tm.elapsed().as_micros() as u64);
        let mut occupied = std::collections::BTreeSet::new();
        assert!(
            w.mice
                .iter()
                .filter(|m| m.alive)
                .all(|m| occupied.insert(m.pos)),
            "overlapping mice after seed {seed}, rotation {rotation}, turn {}",
            w.turn - 1
        );
        for (stat, team) in stats.iter_mut().zip(&w.teams) {
            if team.evacuated > 0 {
                stat.events[2].get_or_insert(w.turn - 1);
            }
            for result in team
                .last_moves
                .iter()
                .filter(|r| r.reason == "invalid" || r.reason == "noCheese")
            {
                stat.reject(w.turn - 1, &result.mouse_id, &result.reason);
            }
        }
        ticks.push(tick.elapsed().as_micros() as u64);
    }
    w.finish();
    let mut teams = Vec::new();
    for (i, (team, stat)) in w.teams.iter().zip(stats).enumerate() {
        let [first_seen, first_close, first_evac] = stat.events;
        let live_frames = stat.decisions.len();
        teams.push(json!({
            "seat":i, "profile":names[i], "score":team.score, "coins":team.coins_delivered,
            "evac":team.evacuated, "losses":team.lost, "kills":team.kills,
            "penalties":team.penalties, "first_seen":first_seen, "first_close":first_close,
            "first_evac":first_evac, "invalid":stat.invalid, "invalid_sample":stat.invalid_sample,
            "think_us":quant(stat.decisions), "live_frames":live_frames
        }));
    }
    println!(
        "{}",
        json!({
            "seed":seed, "rotation":rotation, "elapsed_ms":wall.elapsed().as_millis(),
            "turns":w.turn, "initial_zones":initial_zones, "squad_size":p.squad_size,
            "turn_us":quant(ticks), "engine_us":quant(judge), "observe_us":quant(obs_us), "teams":teams
        })
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use escape_bench::api::MouseDto;

    #[test]
    fn every_player_accepts_the_same_observation_interface() {
        let arena = Arena {
            round_id: "local-round".into(),
            mice: vec![MouseDto {
                id: "mouse".into(),
                hp: 100,
                speed: 5,
                facing: "right".into(),
                position: [1, 1],
                ..Default::default()
            }],
            cells: vec![[1, 1], [2, 1]],
            ..Default::default()
        };
        let profiles = [
            "surveyor",
            "v2",
            "adaptive",
            "opportunist",
            "relay",
            "courier-trail",
            "exit-queue",
            "hit-and-loot",
            "score-risk",
            "customs",
            "teleport-scout",
            "navigator-v0",
            "navigator-v1",
            "navigator-v3",
            "navigator-v4",
            "expedition",
            "expedition-global",
            "free-scout",
            "raider",
        ];
        for name in profiles
            .into_iter()
            .chain(ANALYZERS.iter().map(|&(name, _)| name))
        {
            let mut player = alternative(name);
            let mut stats = Stats::default();
            for turn_no in 0..3 {
                let arena = Arena {
                    turn_no,
                    ..arena.clone()
                };
                let cmd = player(&arena, 900 - turn_no, 0);
                checked_command(&arena, cmd, &mut stats, Params::default().recall_threshold);
            }
            assert_eq!(stats.invalid, 0, "{name}");
        }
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
