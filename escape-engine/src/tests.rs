//! Checks taken from the examples and statements in the published rules.
use crate::api::MouseCmd;
use crate::engine::{TeamCmd, World};
use crate::map::Grid;
use crate::model::*;
use crate::params::Params;

pub(crate) fn open_world(n: i32) -> World {
    let mut tiles = vec![Tile::Floor; (n * n) as usize];
    for i in 0..n {
        for (x, y) in [(i, 0), (i, n - 1), (0, i), (n - 1, i)] {
            tiles[(y * n + x) as usize] = Tile::Wall;
        }
    }
    let g = Grid { w: n, h: n, tiles, center: (n - 2, n - 2), radius: n / 2, outer_ring: -10, mid_ring: -10, spawns: vec![] };
    let mut w = World::new(Params::default(), g, 3, "t".into());
    w.full = false;
    w.add_team("a", "a");
    w.add_team("b", "b");
    w
}

pub(crate) fn put(w: &mut World, team: usize, id: &str, pos: Pos, facing: Dir) -> usize {
    w.mice.push(Mouse {
        id: id.into(),
        team,
        pos,
        facing,
        hp: 100,
        coins: 0,
        cheese: 0,
        eq: Equipment::default(),
        dash_ready_at: 0,
        immunity: 0,
        left_spawn: true,
        spawned_at: 0,
        alive: true,
        trail: vec![pos],
        distance: 0,
        ring_run: 0,
    });
    w.mice.len() - 1
}

pub(crate) fn mv(id: &str, path: &[Pos]) -> MouseCmd {
    MouseCmd { id: id.into(), path: Some(path.iter().map(|q| [q.0, q.1]).collect()), ..Default::default() }
}

pub(crate) fn run(w: &mut World, a: Vec<MouseCmd>, b: Vec<MouseCmd>) {
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: false, mice: a }), Some(TeamCmd { recall: false, mice: b })]);
}

#[test]
fn doc_example_move_truncated_by_wall() {
    let mut w = open_world(30);
    w.grid.set((12, 8), Tile::Wall);
    let m = put(&mut w, 0, "mouse-1", (10, 7), Dir::Up);
    run(&mut w, vec![mv("mouse-1", &[(11, 7), (12, 7), (12, 8)])], vec![]);
    assert_eq!(w.mice[m].pos, (12, 7));
    assert_eq!(w.mice[m].facing, Dir::Right);
    let r = &w.teams[0].last_moves[0];
    assert_eq!((r.requested, r.steps, r.completed, r.reason.as_str(), r.position), (3, 2, false, "wall", [12, 7]));
}

#[test]
fn diagonal_or_gap_or_too_long_is_invalid_whole() {
    let mut w = open_world(30);
    let m = put(&mut w, 0, "m", (10, 10), Dir::Up);
    run(&mut w, vec![mv("m", &[(11, 10), (12, 11)])], vec![]);
    assert_eq!(w.mice[m].pos, (10, 10));
    assert_eq!(w.teams[0].last_moves[0].reason, "invalid");
    run(&mut w, vec![mv("m", &[(11, 10), (12, 10), (13, 10), (14, 10), (15, 10), (16, 10)])], vec![]);
    assert_eq!(w.mice[m].pos, (10, 10));
}

#[test]
fn doc_example_dash_and_damage_by_side() {
    for (target_facing, dmg) in [(Dir::Left, 20), (Dir::Up, 30), (Dir::Right, 50)] {
        let mut w = open_world(30);
        let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
        let t = put(&mut w, 1, "t", (14, 5), target_facing);
        let mut path: Vec<Pos> = (6..=13).map(|x| (x, 5)).collect();
        path.push((14, 5));
        let mut c = mv("a", &path);
        c.target = Some("t".into());
        run(&mut w, vec![c], vec![]);
        assert_eq!(w.mice[a].pos, (13, 5), "stops before the target");
        assert_eq!(w.mice[a].facing, Dir::Right);
        assert_eq!(w.mice[t].hp, 100 - dmg);
        assert_eq!(w.mice[a].dash_ready_at, 4, "next dash on N+4");
    }
}

#[test]
fn dash_range_excludes_target_cell_and_needs_vision() {
    let mut w = open_world(30);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let t = put(&mut w, 1, "t", (15, 5), Dir::Up);
    let mut path: Vec<Pos> = (6..=14).map(|x| (x, 5)).collect(); // 9 steps > 8
    path.push((15, 5));
    let mut c = mv("a", &path);
    c.target = Some("t".into());
    run(&mut w, vec![c.clone()], vec![]);
    assert_eq!(w.mice[t].hp, 100);
    assert_eq!(w.teams[0].last_moves[0].reason, "invalid");
    // boosted range 11 is enough, costs one cheese
    w.mice[0].cheese = 1;
    c.boost = true;
    run(&mut w, vec![c], vec![]);
    assert_eq!(w.mice[t].hp, 70);
    assert_eq!(w.mice[0].cheese, 0);
}

#[test]
fn mutual_kill_and_kill_credit() {
    let mut w = open_world(30);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
    let b = put(&mut w, 1, "b", (6, 5), Dir::Left);
    w.mice[a].hp = 20;
    w.mice[b].hp = 20;
    let mut ca = mv("a", &[(6, 5)]);
    ca.target = Some("b".into());
    let mut cb = mv("b", &[(5, 5)]);
    cb.target = Some("a".into());
    run(&mut w, vec![ca], vec![cb]);
    assert!(!w.mice[a].alive && !w.mice[b].alive);
    assert_eq!((w.teams[0].kills, w.teams[1].kills), (1, 1));
    assert!(w.bags.is_empty(), "nothing carried, no bag");
}

#[test]
fn armor_absorbs_one_hit_immunity_blocks() {
    let mut w = open_world(30);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let t = put(&mut w, 1, "t", (6, 5), Dir::Right);
    w.mice[t].eq.armor = true;
    let mut c = mv("a", &[(6, 5)]);
    c.target = Some("t".into());
    run(&mut w, vec![c.clone()], vec![]);
    assert_eq!(w.mice[t].hp, 100);
    assert!(!w.mice[t].eq.armor);
    w.mice[0].dash_ready_at = 0;
    w.mice[t].immunity = 3;
    run(&mut w, vec![c], vec![]);
    assert_eq!(w.mice[t].hp, 100);
}

#[test]
fn end_cell_contest_shortest_wins_ties_all_step_back() {
    let mut w = open_world(30);
    let a = put(&mut w, 0, "a", (10, 10), Dir::Up);
    let b = put(&mut w, 1, "b", (13, 10), Dir::Up);
    // a: 2 steps to (12,10); b: 1 step to (12,10)
    run(&mut w, vec![mv("a", &[(11, 10), (12, 10)])], vec![mv("b", &[(12, 10)])]);
    assert_eq!(w.mice[b].pos, (12, 10));
    assert_eq!(w.mice[a].pos, (11, 10));
    assert_eq!(w.teams[0].last_moves[0].reason, "collision");
    // tie: both lose a step
    let mut w = open_world(30);
    let a = put(&mut w, 0, "a", (10, 10), Dir::Up);
    let b = put(&mut w, 1, "b", (12, 10), Dir::Up);
    run(&mut w, vec![mv("a", &[(11, 10)])], vec![mv("b", &[(11, 10)])]);
    assert_eq!((w.mice[a].pos, w.mice[b].pos), ((10, 10), (12, 10)));
    // a standing mouse keeps its cell; mice pass through each other
    let mut w = open_world(30);
    let a = put(&mut w, 0, "a", (10, 10), Dir::Up);
    let b = put(&mut w, 1, "b", (11, 10), Dir::Up);
    run(&mut w, vec![mv("a", &[(11, 10)])], vec![]);
    assert_eq!((w.mice[a].pos, w.mice[b].pos), ((10, 10), (11, 10)));
    run(&mut w, vec![mv("a", &[(11, 10), (12, 10)])], vec![]);
    assert_eq!(w.mice[a].pos, (12, 10));
}

#[test]
fn heal_spends_all_chosen_pieces_and_skips_at_full_hp() {
    let mut w = open_world(30);
    let m = put(&mut w, 0, "m", (5, 5), Dir::Up);
    w.mice[m].cheese = 2;
    run(&mut w, vec![MouseCmd { id: "m".into(), heal: Some(2), ..Default::default() }], vec![]);
    assert_eq!((w.mice[m].hp, w.mice[m].cheese), (100, 2));
    w.mice[m].hp = 90;
    run(&mut w, vec![MouseCmd { id: "m".into(), heal: Some(2), ..Default::default() }], vec![]);
    assert_eq!((w.mice[m].hp, w.mice[m].cheese), (100, 0));
}

#[test]
fn spawn_delay_damage_from_eleventh_turn_and_no_entry() {
    let mut w = open_world(30);
    w.grid.set((5, 5), Tile::Spawn(0));
    w.grid.set((6, 5), Tile::Spawn(0));
    let m = put(&mut w, 0, "m", (5, 5), Dir::Up);
    w.mice[m].left_spawn = false;
    for _ in 0..10 {
        run(&mut w, vec![], vec![]);
    }
    assert_eq!(w.mice[m].hp, 100);
    run(&mut w, vec![], vec![]);
    assert_eq!(w.mice[m].hp, 90);
    // walking inside the zone and out is fine, entering from outside is not
    run(&mut w, vec![mv("m", &[(6, 5), (7, 5), (6, 5)])], vec![]);
    assert_eq!(w.mice[m].pos, (7, 5));
    assert_eq!(w.teams[0].last_moves[0].reason, "spawn");
    // local-123 counts 5 from the exit; test-server shows 4 (live_tests)
    assert_eq!(w.mice[m].immunity, 5);
}

#[test]
fn doc_example_penalty() {
    let mut w = open_world(10);
    w.teams[0].score = 105;
    w.teams[0].exp_lost = 3;
    w.finish();
    assert_eq!(w.teams[0].score, 103);
}

#[test]
fn evacuation_scores_and_ends_expedition_with_penalty() {
    let mut w = open_world(30);
    let exit = (20, 20);
    w.grid.set(exit, Tile::Exit);
    let m = put(&mut w, 0, "m", (19, 20), Dir::Up);
    w.mice[m].coins = 3;
    w.teams[0].exp_lost = 9;
    run(&mut w, vec![mv("m", &[exit])], vec![]);
    assert!(!w.mice[m].alive);
    // 1 + 15*3 = 46, penalty ceil(46 * 0.005 * 9) = 3
    assert_eq!(w.teams[0].score, 43);
}

#[test]
fn hatch_truncates_path_and_hurts_cap_absorbs() {
    let mut w = open_world(30);
    w.traps.push(StaticTrap { kind: TrapKind::Hatch, pos: (7, 5), active_from: 0 });
    let m = put(&mut w, 0, "m", (5, 5), Dir::Up);
    run(&mut w, vec![mv("m", &[(6, 5), (7, 5), (8, 5)])], vec![]);
    assert_eq!(w.mice[m].pos, (7, 5));
    assert_eq!(w.mice[m].hp, 50);
    assert_eq!(w.teams[0].last_trap_events.len(), 1);
    // rearms at N+6: fired on turn 0, inactive through turn 5
    assert_eq!(w.traps[0].active_from, 6);
    let mut w2 = open_world(30);
    w2.traps.push(StaticTrap { kind: TrapKind::Hatch, pos: (6, 5), active_from: 0 });
    let m2 = put(&mut w2, 0, "m", (5, 5), Dir::Up);
    w2.mice[m2].eq.cap = true;
    run(&mut w2, vec![mv("m", &[(6, 5)])], vec![]);
    assert_eq!(w2.mice[m2].hp, 100);
    assert!(!w2.mice[m2].eq.cap);
}

#[test]
fn ball_hits_crossing_mouse() {
    let mut w = open_world(30);
    w.balls.push(Ball { pos: (10, 3), dir: Dir::Down, active_from: 0 });
    let m = put(&mut w, 0, "m", (8, 5), Dir::Up);
    run(&mut w, vec![mv("m", &[(9, 5), (10, 5), (11, 5)])], vec![]);
    assert_eq!(w.mice[m].hp, 25);
}

#[test]
fn death_drops_bag_any_mouse_picks_up() {
    let mut w = open_world(30);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let t = put(&mut w, 1, "t", (6, 5), Dir::Right);
    w.mice[t].hp = 50;
    w.mice[t].coins = 4;
    w.mice[t].eq.boots = true;
    let mut c = mv("a", &[(6, 5)]);
    c.target = Some("t".into());
    run(&mut w, vec![c], vec![]);
    assert!(!w.mice[t].alive);
    assert_eq!(w.bags[&(6, 5)].coins, 4);
    run(&mut w, vec![mv("a", &[(6, 5)])], vec![]);
    assert_eq!(w.mice[0].coins, 4);
    assert!(w.mice[0].eq.boots);
    assert_eq!(w.speed(&w.mice[0]), 7);
}

#[test]
fn recall_only_at_three_or_fewer() {
    let mut w = open_world(30);
    for i in 0..3 {
        put(&mut w, 0, &format!("m{i}"), (5 + i, 5), Dir::Up);
    }
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), None]);
    assert_eq!(w.on_map(0).count(), 0);
    assert_eq!(w.teams[0].lost, 3);
}

#[test]
fn shadow_matches_engine_on_local_match() {
    let mut p = Params::default();
    p.turns = 150;
    p.map_radius = 40;
    let out = crate::runner::play(&p, 5, &[crate::bots::Policy::Collector, crate::bots::Policy::Raider, crate::bots::Policy::Collector], true);
    for rows in &out.journals {
        let text = rows.join("\n");
        let frames = crate::shadow::read_frames(&text);
        let rep = crate::shadow::replay(&frames, &p);
        let j = rep.to_json();
        let pos = &j["fields"]["position"];
        let checked = pos["checked"].as_u64().unwrap();
        let unexplained = pos["unexplained"].as_u64().unwrap();
        assert!(checked > 100, "{j}");
        assert!(unexplained * 50 <= checked, "too many unexplained position mismatches: {j}");
    }
}

#[test]
fn penalty_is_exact_ceiling() {
    use crate::engine::penalty;
    let rate = Params::default().penalty_rate;
    // ceil(S * 0.005 * L) == ceil(S * L / 200) exactly, for every S and L in range
    for s in 0..=3000i64 {
        for l in 0..=40u32 {
            let n = s * l as i64;
            let want = (n + 199) / 200;
            assert_eq!(penalty(s, rate, l), want, "S={s} L={l}");
        }
    }
    assert_eq!(penalty(140, rate, 10), 7);
    assert_eq!(penalty(105, rate, 3), 2);
    assert_eq!(penalty(-50, rate, 3), 0);
    assert_eq!(penalty(140, rate, 0), 0);
    assert_eq!(penalty(i64::MAX / 2, rate, 40), (((i64::MAX / 2) as i128 * 40 + 199) / 200) as i64, "no overflow");
}

#[test]
fn trap_under_mouse_interrupts_its_move() {
    for (kind, reason) in [(TrapKind::Hatch, "trap"), (TrapKind::Teleport, "teleport")] {
        let mut w = open_world(30);
        w.traps.push(StaticTrap { kind, pos: (5, 5), active_from: 0 });
        let m = put(&mut w, 0, "m", (5, 5), Dir::Up);
        run(&mut w, vec![mv("m", &[(6, 5), (7, 5)])], vec![]);
        assert_ne!(w.mice[m].pos, (7, 5));
        let r = &w.teams[0].last_moves[0];
        assert_eq!((r.steps, r.reason.as_str(), r.completed), (0, reason, false));
    }
}

#[test]
fn bag_contents_hidden_in_observation() {
    let mut w = open_world(30);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.bags.insert((7, 5), Bag { coins: 3, cheese: 1, items: [1, 0, 0, 0] });
    w.refresh_vision();
    let a = crate::obs::observe(&w, 0);
    assert_eq!(a.bags.len(), 1);
    assert_eq!(a.bags[0], crate::api::BagDto { position: [7, 5], ..Default::default() });
}

// ---------------------------------------------------------------------------
// Audit of 11 Dec: the four escape-bench reproducers, now part of the regular
// suite, and seven further scenarios.

fn boosted_dash_on_trap(kind: TrapKind) -> World {
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 1, "t", (7, 5), Dir::Right);
    w.mice[a].cheese = 1;
    w.traps.push(StaticTrap { kind, pos: (5, 5), active_from: 0 });
    let mut c = mv("a", &[(6, 5), (7, 5)]);
    c.target = Some("t".into());
    c.boost = true;
    run(&mut w, vec![c], vec![]);
    w
}

#[test]
fn bench_exact_penalty() {
    let mut w = open_world(10);
    w.teams[0].score = 140;
    w.teams[0].exp_lost = 10;
    w.finish();
    assert_eq!(w.teams[0].score, 133);
}

#[test]
fn bench_hidden_bag() {
    let mut w = open_world(16);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.bags.insert((6, 5), Bag { coins: 1, cheese: 0, items: [0; 4], ..Default::default() });
    w.refresh_vision();
    let before = serde_json::to_string(&crate::obs::observe(&w, 0)).unwrap();
    w.bags.get_mut(&(6, 5)).unwrap().coins = 5;
    let after = serde_json::to_string(&crate::obs::observe(&w, 0)).unwrap();
    assert!(before.contains("\"bags\":[{"));
    assert_eq!(before, after);
}

#[test]
fn bench_hatch_stops_dash() {
    let w = boosted_dash_on_trap(TrapKind::Hatch);
    assert_eq!((w.mice[0].pos, w.mice[1].hp), ((5, 5), 100));
}

#[test]
fn bench_teleport_cost() {
    let w = boosted_dash_on_trap(TrapKind::Teleport);
    assert_eq!((w.mice[0].cheese, w.mice[0].dash_ready_at), (0, 4));
    assert_eq!(w.mice[1].hp, 100);
}

#[test]
fn audit_recall_dash() {
    let mut w = open_world(16);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let t = put(&mut w, 1, "t", (6, 5), Dir::Right);
    w.refresh_vision();
    let mut c = mv("a", &[(6, 5)]);
    c.target = Some("t".into());
    w.step(&[Some(TeamCmd { recall: true, mice: vec![c] }), None]);
    assert_eq!(w.mice[t].hp, 100);
}

#[test]
fn audit_truncated_exit() {
    let mut w = open_world(16);
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.grid.set((6, 5), Tile::Exit);
    w.grid.set((7, 5), Tile::Wall);
    run(&mut w, vec![mv("a", &[(6, 5), (7, 5)])], vec![]);
    assert!(!w.mice[m].alive);
    assert_eq!(w.teams[0].evacuated, 1);
    let r = &w.teams[0].last_moves[0];
    assert!(!r.alive, "{r:?}");
}

#[test]
fn audit_extended_vision_occlusion() {
    let mut w = open_world(16);
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 0, "b", (6, 5), Dir::Right);
    w.grid.set((5, 4), Tile::Wall);
    w.refresh_vision();
    assert!(w.sees(m, (6, 5)));
    assert!(!w.sees(m, (7, 5)));
}

#[test]
fn audit_four_trail_cells() {
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (2, 5), Dir::Right);
    put(&mut w, 1, "t", (9, 5), Dir::Left);
    run(&mut w, vec![mv("a", &[(3, 5), (4, 5), (5, 5), (6, 5), (7, 5)])], vec![]);
    assert_eq!(w.mice[a].trail, vec![(4, 5), (5, 5), (6, 5), (7, 5)]);
}

#[test]
fn audit_shadow_reopens_passage() {
    use crate::{api::Arena, shadow::*};
    let mut m = Memory::default();
    let mut a = Arena { round_id: "A".into(), walls: vec![[5, 5]], ..Default::default() };
    m.absorb(&a);
    a.turn_no += 1;
    a.walls.clear();
    a.cells = vec![[5, 5]];
    m.absorb(&a);
    assert_eq!(world_from(&a, &m, &Params::default()).grid.tile((5, 5)), Tile::Floor);
}

#[test]
fn audit_shadow_unknown() {
    use crate::{api::Arena, shadow::*};
    let mut m = Memory::default();
    let a = Arena { round_id: "A".into(), cells: vec![[5, 5]], ..Default::default() };
    m.absorb(&a);
    assert!(!crate::valid::bfs_tree(&world_from(&a, &m, &Params::default()), (5, 5), 3, false).contains_key(&(7, 5)));
}

#[test]
fn audit_collision_cascade() {
    let mut w = open_world(76);
    let mut cmds = vec![];
    for i in 1..=68 {
        let id = format!("m{i}");
        let team = (i as usize - 1) / 10;
        while w.teams.len() <= team {
            w.add_team(&team.to_string(), "t");
        }
        put(&mut w, team, &id, (i, 5), Dir::Right);
        if cmds.len() <= team {
            cmds.push(Some(TeamCmd::default()));
        }
        if i < 68 {
            cmds[team].as_mut().unwrap().mice.push(mv(&id, &[(i + 1, 5)]));
        }
    }
    w.refresh_vision();
    w.step(&cmds);
    let unique: std::collections::HashSet<_> = w.mice.iter().map(|m| m.pos).collect();
    assert_eq!(unique.len(), 68);
}

// --- priority 1 follow-ups ----------------------------------------------------

#[test]
fn penalty_rate_configs_stay_compatible_and_exact() {
    use crate::params::Rate;
    for (json, num, den) in [
        (r#"{"penalty_rate": 0.005}"#, 1, 200),
        (r#"{"penalty_rate": "0.005"}"#, 1, 200),
        (r#"{"penalty_rate": "1/200"}"#, 1, 200),
        (r#"{"penalty_rate": [5, 1000]}"#, 5, 1000),
        (r#"{"penalty_rate": 5e-3}"#, 1, 200),
        (r#"{"penalty_rate": 0.01}"#, 1, 100),
        (r#"{}"#, 5, 1000),
    ] {
        let p: Params = serde_json::from_str(json).unwrap();
        assert_eq!(p.penalty_rate.num * den, num * p.penalty_rate.den, "{json}");
    }
    // round trip through the old numeric form
    let p: Params = serde_json::from_str(&serde_json::to_string(&Params::default()).unwrap()).unwrap();
    assert_eq!(p.penalty_rate.ceil_mul(140, 10), 7);
    assert!(serde_json::from_str::<Params>(r#"{"penalty_rate": -0.1}"#).is_err());
    assert_eq!(Rate::parse("0.01").unwrap().ceil_mul(140, 10), 14);
}

#[test]
fn penalty_zero_losses_and_last_turn_gains_first() {
    let mut w = open_world(10);
    w.teams[0].score = 140;
    w.finish();
    assert_eq!(w.teams[0].score, 140, "no losses, no penalty");
    // the last mouse evacuates 5 coins on the same turn: S = 140 + 76 = 216,
    // penalty ceil(216 * 0.005 * 10) = ceil(10.8) = 11
    let mut w = open_world(16);
    w.grid.set((6, 5), Tile::Exit);
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.mice[m].coins = 5;
    w.teams[0].score = 140;
    w.teams[0].exp_lost = 10;
    run(&mut w, vec![mv("a", &[(6, 5)])], vec![]);
    assert_eq!(w.teams[0].score, 216 - 11);
}

#[test]
fn invalid_dash_on_trap_pays_nothing_teleport_still_moves() {
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 1, "t", (7, 5), Dir::Right);
    w.mice[a].cheese = 1;
    w.traps.push(StaticTrap { kind: TrapKind::Teleport, pos: (5, 5), active_from: 0 });
    // last step does not match the head (facing right, path ends going down): invalid
    let mut c = mv("a", &[(5, 6), (6, 6), (7, 6), (7, 5)]);
    c.target = Some("t".into());
    c.boost = true;
    run(&mut w, vec![c], vec![]);
    assert_eq!((w.mice[a].cheese, w.mice[a].dash_ready_at), (1, 0));
    assert_ne!(w.mice[a].pos, (5, 5), "teleport is the trap's effect");
    assert_eq!(w.teams[0].last_moves[0].reason, "invalid");
}

#[test]
fn pickup_takes_real_bag_contents_while_observation_hides_them() {
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.bags.insert((6, 5), Bag { coins: 7, cheese: 1, items: [1, 0, 1, 0] });
    w.refresh_vision();
    let o = serde_json::to_value(crate::obs::observe(&w, 0)).unwrap();
    assert_eq!(o["bags"], serde_json::json!([{"position": [6, 5], "coins": 0, "cheese": 0, "armor": 0, "belt": 0, "boots": 0}]));
    run(&mut w, vec![mv("a", &[(6, 5)])], vec![]);
    let m = &w.mice[a];
    assert_eq!((m.coins, m.cheese, m.eq.boots, m.eq.armor), (5, 1, true, true));
    // what did not fit stays in the bag
    assert_eq!(w.bags[&(6, 5)].coins, 2);
}

#[test]
fn shadow_bag_is_unknown_not_empty() {
    use crate::{api::*, shadow::*};
    let a = Arena {
        round_id: "A".into(),
        cells: vec![[5, 5], [6, 5]],
        mice: vec![MouseDto { id: "a".into(), position: [5, 5], facing: "right".into(), hp: 100, ..Default::default() }],
        bags: vec![BagDto { position: [6, 5], ..Default::default() }],
        ..Default::default()
    };
    let mut mem = Memory::default();
    mem.absorb(&a);
    let cmd = Command { mice: vec![mv("a", &[(6, 5)])], ..Default::default() };
    let (pred, w) = predict(&a, &mem, &cmd, &Params::default());
    assert!(w.bags.contains_key(&(6, 5)), "an unknown bag is not removed as if empty");
    assert_eq!(pred.mice[0].pocket.coins, 0);
}

#[test]
fn recall_threshold_counts_mice_at_turn_start() {
    // four on the map: recall ignored, actions run
    let mut w = open_world(20);
    for i in 0..4 {
        put(&mut w, 0, &format!("m{i}"), (5, 5 + i), Dir::Right);
    }
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: true, mice: vec![mv("m0", &[(6, 5)])] }), None]);
    assert_eq!(w.on_map(0).count(), 4);
    assert_eq!(w.mice[0].pos, (6, 5));
    // three: recalled, own actions skipped, enemy hits before phase 6 still land
    let mut w = open_world(20);
    for i in 0..3 {
        put(&mut w, 0, &format!("m{i}"), (5, 5 + 2 * i), Dir::Up);
    }
    let e = put(&mut w, 1, "e", (6, 9), Dir::Left);
    w.mice[2].hp = 30; // m2 at (5,9), hit from the side: 30 -> dies before recall
    w.mice[0].cheese = 1;
    w.mice[0].hp = 60;
    w.refresh_vision();
    let mut hit = mv("e", &[(5, 9)]);
    hit.target = Some("m2".into());
    let heal = MouseCmd { id: "m0".into(), heal: Some(1), ..Default::default() };
    w.step(&[Some(TeamCmd { recall: true, mice: vec![heal] }), Some(TeamCmd { recall: false, mice: vec![hit] })]);
    assert_eq!(w.on_map(0).count(), 0);
    assert_eq!((w.mice[0].hp, w.mice[0].cheese), (60, 1), "own heal skipped");
    assert_eq!(w.fate(2), Fate::Dead);
    assert_eq!(w.fate(0), Fate::Recalled);
    assert_eq!(w.teams[1].kills, 1);
    assert_eq!(w.teams[0].exp_lost, 0, "expedition closed");
    assert!(w.mice[e].alive);
    // four at the start, one dies this turn: recall still not accepted
    let mut w = open_world(20);
    for i in 0..4 {
        put(&mut w, 0, &format!("m{i}"), (5, 5 + 2 * i), Dir::Up);
    }
    put(&mut w, 1, "e", (6, 11), Dir::Left);
    w.mice[3].hp = 30;
    w.refresh_vision();
    let mut hit = mv("e", &[(5, 11)]);
    hit.target = Some("m3".into());
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), Some(TeamCmd { recall: false, mice: vec![hit] })]);
    assert_eq!(w.on_map(0).count(), 3);
}

#[test]
fn truncated_exit_keeps_move_result_and_reports_fate() {
    let mut w = open_world(16);
    w.grid.set((6, 5), Tile::Exit);
    w.grid.set((7, 5), Tile::Wall);
    let m = put(&mut w, 0, "a", (5, 5), Dir::Right);
    w.mice[m].coins = 2;
    run(&mut w, vec![mv("a", &[(6, 5), (7, 5)])], vec![]);
    let r = &w.teams[0].last_moves[0];
    assert_eq!((r.steps, r.reason.as_str(), r.completed, r.alive), (1, "wall", false, false));
    assert_eq!(w.teams[0].score, 31);
    assert_eq!(w.fate(m), Fate::Evacuated);
    let evacuated = vec![MouseOutcome { mouse_id: "a".into(), fate: Fate::Evacuated }];
    assert_eq!(w.teams[0].last_outcomes, evacuated);
    let local = crate::obs::observe_local(&w, 0);
    assert_eq!(local.outcomes, evacuated);
    // the wire DTO gains no field for it
    let wire = serde_json::to_string(&local.arena).unwrap();
    assert!(!wire.contains("fate") && !wire.contains("evacuated"));
}

// --- priority 2 follow-ups ----------------------------------------------------

#[test]
fn mouse_ahead_blocks_extended_view_for_seen_by_and_dash() {
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 0, "b", (6, 5), Dir::Right);
    let e = put(&mut w, 1, "e", (8, 5), Dir::Up);
    w.grid.set((5, 4), Tile::Wall);
    w.refresh_vision();
    assert!(w.sees(a, (6, 5)) && !w.sees(a, (8, 5)));
    let o = crate::obs::observe(&w, 0);
    let seen = o.enemy.iter().find(|x| x.id == "e").unwrap();
    assert_eq!(seen.seen_by.as_deref(), Some(&["b".to_string()][..]), "personal seenBy");
    // a may not dash at e (not in its own view), b may
    let mut c = mv("a", &[(5, 6), (6, 6), (7, 6), (7, 5), (8, 5)]);
    c.target = Some("e".into());
    w.mice[a].facing = Dir::Right;
    let mut ca = mv("a", &[(6, 5), (7, 5), (8, 5)]);
    ca.target = Some("e".into());
    run(&mut w, vec![ca], vec![]);
    assert_eq!(w.mice[e].hp, 100);
    assert_eq!(w.teams[0].last_moves[0].reason, "invalid");
    let _ = c;
    // union with a second scout that sees the cell behind b
    let mut w = open_world(16);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    put(&mut w, 0, "b", (6, 5), Dir::Right);
    put(&mut w, 0, "c", (7, 8), Dir::Up);
    put(&mut w, 1, "e", (7, 5), Dir::Up);
    w.grid.set((5, 4), Tile::Wall);
    w.refresh_vision();
    let o = crate::obs::observe(&w, 0);
    let seen = o.enemy.iter().find(|x| x.id == "e").unwrap();
    assert_eq!(seen.seen_by.clone().unwrap(), vec!["b".to_string(), "c".to_string()]);
}

#[test]
fn trail_counts_walked_cells_with_truncation_and_without_dash_target() {
    // truncated move
    let mut w = open_world(16);
    w.grid.set((5, 5), Tile::Wall);
    let a = put(&mut w, 0, "a", (2, 5), Dir::Right);
    run(&mut w, vec![mv("a", &[(3, 5), (4, 5), (5, 5), (6, 5)])], vec![]);
    assert_eq!(w.mice[a].trail, vec![(2, 5), (3, 5), (4, 5)]);
    // dash: cells up to the stop, not the target's cell
    let mut w = open_world(16);
    let a = put(&mut w, 0, "a", (2, 5), Dir::Right);
    put(&mut w, 1, "t", (6, 5), Dir::Up);
    let mut c = mv("a", &[(3, 5), (4, 5), (5, 5), (6, 5)]);
    c.target = Some("t".into());
    run(&mut w, vec![c], vec![]);
    assert_eq!(w.mice[a].trail, vec![(2, 5), (3, 5), (4, 5), (5, 5)]);
    assert!(!w.mice[a].trail.contains(&(6, 5)));
}

#[test]
fn enemy_trail_only_for_visible_enemies_and_not_on_the_wire() {
    let mut w = open_world(20);
    put(&mut w, 0, "a", (2, 5), Dir::Right);
    put(&mut w, 1, "seen", (8, 5), Dir::Left);
    put(&mut w, 1, "hidden", (1, 10), Dir::Up); // behind a's head line (x < 2)
    run(&mut w, vec![], vec![mv("seen", &[(9, 5), (10, 5)]), mv("hidden", &[(1, 11)])]);
    let local = crate::obs::observe_local(&w, 0);
    assert_eq!(local.enemy_trails.get("seen"), Some(&vec![(8, 5), (9, 5), (10, 5)]));
    assert!(!local.enemy_trails.contains_key("hidden"));
    let wire = serde_json::to_string(&local.arena).unwrap();
    assert!(!wire.contains("trail"));
}

#[test]
fn shadow_memory_freshness_both_ways_repeats_late_frames_and_rounds() {
    use crate::{api::Arena, shadow::*};
    let frame = |turn: u32, walls: Vec<[i32; 2]>, cells: Vec<[i32; 2]>| Arena { round_id: "A".into(), turn_no: turn, walls, cells, ..Default::default() };
    let mut m = Memory::default();
    m.absorb(&frame(1, vec![], vec![[5, 5]]));
    m.absorb(&frame(2, vec![[5, 5]], vec![]));
    assert_eq!(m.seen((5, 5)), Some(Seen::Wall), "passage -> wall");
    m.absorb(&frame(3, vec![], vec![[5, 5]]));
    assert_eq!(m.seen((5, 5)), Some(Seen::Passage), "wall -> passage");
    m.absorb(&frame(3, vec![], vec![[5, 5]]));
    assert_eq!(m.seen((5, 5)), Some(Seen::Passage), "repeat");
    m.absorb(&frame(2, vec![[5, 5]], vec![]));
    assert_eq!(m.seen((5, 5)), Some(Seen::Passage), "late frame does not overwrite");
    let w = world_from(&frame(3, vec![], vec![]), &m, &Params::default());
    assert_eq!(w.grid.tile((5, 5)), Tile::Floor);
    assert_eq!(w.grid.tile((6, 6)), Tile::Unknown);
    assert_eq!(world_hypothetical(&frame(3, vec![], vec![]), &m, &Params::default()).grid.tile((6, 6)), Tile::Floor);
    m.absorb(&Arena { round_id: "B".into(), turn_no: 1, ..Default::default() });
    assert_eq!(m.seen((5, 5)), None, "new round resets");
}

#[test]
fn ball_hypothesis_is_configurable() {
    for (single, expect_second) in [(true, 100), (false, 25)] {
        let mut w = open_world(30);
        w.p.ball_single_hit = single;
        w.balls.push(Ball { pos: (10, 3), dir: Dir::Down, active_from: 0 });
        put(&mut w, 0, "a", (10, 4), Dir::Up);
        let b = put(&mut w, 1, "b", (10, 6), Dir::Up);
        run(&mut w, vec![], vec![]);
        assert_eq!(w.mice[0].hp, 25);
        assert_eq!(w.mice[b].hp, expect_second);
        assert_eq!(w.balls[0].active_from, 6, "disarmed until N + ball_rearm (hypothesis)");
    }
}

#[test]
fn truncated_exit_signal_is_distinct_from_death_and_recall_and_not_early() {
    use crate::obs::observe_local;
    let mut w = open_world(20);
    w.grid.set((6, 5), Tile::Exit);
    w.grid.set((7, 5), Tile::Wall);
    w.grid.set((7, 9), Tile::Wall);
    let a = put(&mut w, 0, "a", (5, 5), Dir::Right); // exit, then the wall
    let b = put(&mut w, 0, "b", (5, 9), Dir::Right); // the wall, then a ball
    w.mice[a].coins = 2;
    w.balls.push(Ball { pos: (6, 11), dir: Dir::Up, active_from: 0 });
    w.mice[b].hp = 50;
    w.refresh_vision();

    // before the move nothing in the observation marks the exit
    let early = observe_local(&w, 0);
    assert!(early.outcomes.is_empty());
    let wire = serde_json::to_string(&early.arena).unwrap();
    assert!(!wire.to_lowercase().contains("exit"));
    assert!(early.arena.cells.contains(&[6, 5]), "the exit looks like any passage");

    run(&mut w, vec![mv("a", &[(6, 5), (7, 5)]), mv("b", &[(6, 9), (7, 9)])], vec![]);
    let local = observe_local(&w, 0);
    let mv_of = |id: &str| local.arena.moves.iter().find(|r| r.mouse_id == id).unwrap().clone();
    let (ra, rb) = (mv_of("a"), mv_of("b"));
    // the evacuated mouse keeps its movement facts (cut by the wall) ...
    assert_eq!((ra.steps, ra.reason.as_str(), ra.completed, ra.alive), (1, "wall", false, false));
    // ... a mouse killed by a ball reports "dead" in local-123 ("trap" on
    // the test server, see live_tests) over its wall cut (one reason per move)
    assert_eq!((rb.steps, rb.reason.as_str(), rb.completed, rb.alive), (1, "dead", false, false));
    // the explicit outcome names both without inference
    assert_eq!(local.outcomes, vec![
        MouseOutcome { mouse_id: "a".into(), fate: Fate::Evacuated },
        MouseOutcome { mouse_id: "b".into(), fate: Fate::Dead },
    ]);
    assert_eq!((w.fate(a), w.fate(b)), (Fate::Evacuated, Fate::Dead));
    // 1 + 15*2 = 31; both left the map, the expedition closes with L = 1:
    // penalty ceil(31 * 0.005 * 1) = 1
    assert_eq!((w.teams[0].evacuated, w.teams[0].score), (1, 30));
    // the signal is per turn
    run(&mut w, vec![], vec![]);
    assert!(observe_local(&w, 0).outcomes.is_empty());

    // a killed mouse whose own command was invalid: moves says "invalid", not
    // "dead", so "alive false + reason not dead/recalled" is no proof of an exit
    let mut w = open_world(20);
    put(&mut w, 0, "c", (6, 5), Dir::Up);
    w.mice[0].hp = 20;
    put(&mut w, 1, "e", (5, 5), Dir::Right);
    w.refresh_vision();
    let mut hit = mv("e", &[(6, 5)]);
    hit.target = Some("c".into());
    run(&mut w, vec![mv("c", &[(8, 5)])], vec![hit]);
    let local = observe_local(&w, 0);
    let rc = &local.arena.moves[0];
    assert_eq!((rc.alive, rc.reason.as_str()), (false, "invalid"));
    assert_eq!(local.outcomes, vec![MouseOutcome { mouse_id: "c".into(), fate: Fate::Dead }]);

    // recall gives its own fate
    let mut w = open_world(20);
    put(&mut w, 0, "r", (5, 5), Dir::Up);
    w.refresh_vision();
    w.step(&[Some(TeamCmd { recall: true, mice: vec![] }), None]);
    assert_eq!(observe_local(&w, 0).outcomes, vec![MouseOutcome { mouse_id: "r".into(), fate: Fate::Recalled }]);
}

#[test]
fn print_local_view_example() {
    let mut w = open_world(12);
    w.grid.set((6, 5), Tile::Exit);
    w.grid.set((7, 5), Tile::Wall);
    w.round_id = "local-1".into();
    let a = put(&mut w, 0, "mouse-1", (5, 5), Dir::Right);
    w.mice[a].coins = 2;
    run(&mut w, vec![mv("mouse-1", &[(6, 5), (7, 5)])], vec![]);
    let v = crate::obs::observe_local(&w, 0);
    let out = serde_json::json!({"moves": v.arena.moves, "outcomes": v.outcomes, "mice": v.arena.mice});
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

#[test]
fn shadow_ignores_late_frame_of_finished_round() {
    use crate::{api::Arena, shadow::*};
    let frame = |round: &str, turn: u32, cells: Vec<[i32; 2]>| Arena { round_id: round.into(), turn_no: turn, cells, ..Default::default() };
    let mut m = Memory::default();
    assert!(m.absorb(&frame("A", 80, vec![[1, 1]])));
    assert!(m.absorb(&frame("B", 1, vec![[5, 5]])));
    assert!(!m.absorb(&frame("A", 79, vec![[9, 9]])), "late frame of finished A is rejected");
    assert_eq!(m.round_id, "B", "B stays active");
    assert_eq!(m.seen((5, 5)), Some(Seen::Passage), "B observations kept");
    assert_eq!(m.seen((9, 9)), None, "cells of the late A frame not added");
    assert_eq!(m.seen((1, 1)), None, "nothing of A survives in B's map");
    // B keeps going after the late frame
    assert!(m.absorb(&frame("B", 2, vec![[6, 5]])));
    assert_eq!((m.seen((5, 5)), m.seen((6, 5))), (Some(Seen::Passage), Some(Seen::Passage)));
    // a normal switch B -> C still resets the map
    assert!(m.absorb(&frame("C", 1, vec![[7, 7]])));
    assert_eq!(m.round_id, "C");
    assert_eq!((m.seen((5, 5)), m.seen((7, 7))), (None, Some(Seen::Passage)));
    // and late frames of both finished rounds stay out
    assert!(!m.absorb(&frame("B", 3, vec![[8, 8]])));
    assert!(!m.absorb(&frame("A", 81, vec![[8, 8]])));
    assert_eq!((m.round_id.as_str(), m.seen((8, 8))), ("C", None));
}

#[test]
fn shadow_replay_skips_late_frame_without_losing_the_round() {
    use crate::{api::*, shadow::*};
    let mouse = |x: i32| MouseDto { id: "m".into(), position: [x, 5], facing: "right".into(), hp: 100, speed: 5, immunity_turns: 1, ..Default::default() };
    let cells: Vec<[i32; 2]> = (1..12).map(|x| [x, 5]).collect();
    let arena = |round: &str, turn: u32, x: i32| Arena { round_id: round.into(), turn_no: turn, cells: cells.clone(), mice: vec![mouse(x)], ..Default::default() };
    let go = Command { mice: vec![MouseCmd { id: "m".into(), path: Some(vec![[3, 5]]), ..Default::default() }], ..Default::default() };
    let frames = vec![
        Frame::new(arena("A", 80, 2), None),
        Frame::new(arena("B", 1, 2), Some(go.clone())),
        Frame::new(arena("A", 79, 4), None),
        Frame::new(arena("B", 2, 3), None),
    ];
    let rep = replay(&frames, &Params::default());
    // the late A:79 is skipped and B:1 -> B:2 is still checked
    assert_eq!(rep.pairs, 1);
    let pos = &rep.fields["position"];
    assert_eq!((pos.checked, pos.matched), (1, 1));
}
