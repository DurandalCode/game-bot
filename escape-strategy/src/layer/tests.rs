use super::*;
use crate::{Kind, OptionPath};

fn ally(id: &str, p: Pos) -> Ally {
    Ally {
        mouse: Mouse {
            id: id.into(),
            pos: p,
            hp: 100,
            ..Default::default()
        },
        facing: Dir::Right,
        dash_ready: Some(true),
    }
}
fn frame(t: i32) -> Observation {
    Observation {
        round_id: "A".into(),
        trip_id: "1".into(),
        turn: t,
        remaining: 80,
        mice: vec![ally("one", (0, 0))],
        ..Default::default()
    }
}
fn row(t: i32, end: i32) -> Observation {
    let mut o = frame(t);
    o.visible = (0..=end).map(|x| Visible::passage((x, 0))).collect();
    o
}
fn pile(o: &mut Observation, p: Pos, r: Resource, n: i32) {
    o.visible
        .iter_mut()
        .find(|c| c.pos == p)
        .unwrap()
        .loot
        .push((r, n));
}
fn pick(k: Kind) -> impl FnOnce(&State) -> Plan {
    move |s| Plan {
        choices: s
            .options
            .iter()
            .position(|v| v.kind == k)
            .into_iter()
            .collect(),
        utility: 0.,
    }
}
fn none(_: &State) -> Plan {
    Plan::default()
}
fn option(d: &Decision, k: Kind) -> Option<&OptionPath> {
    d.state.options.iter().find(|p| p.kind == k)
}

#[test]
fn unknown_center_advances_to_known_frontier() {
    let mut o = row(1, 4);
    for x in -1..=4 {
        for y in [-1, 1] {
            o.visible.push(Visible::cell((x, y), Terrain::Wall));
        }
    }
    o.visible.push(Visible::cell((-1, 0), Terrain::Wall));
    let mut w = WorldModel::default();
    let d = w.step(o, pick(Kind::Frontier)).unwrap();
    assert_eq!(w.center_hint(), None);
    assert_eq!(w.exit(), None);
    assert_eq!(d.orders[0].expected_endpoint, (4, 0));
    let f = option(&d, Kind::Frontier).unwrap();
    assert_eq!(f.target, (4, 0));
    assert!(f.amount > 0);
    assert_eq!(w.terrain((5, 0)), Terrain::Unknown);
    assert_eq!(
        d.details[d.orders[0].choice.unwrap()].facing,
        Some(Dir::Right)
    );
}
#[test]
fn dead_end_and_fog_do_not_connect_to_a_visible_island() {
    let mut o = row(1, 1);
    for p in [(-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (2, 0)] {
        o.visible.push(Visible::cell(p, Terrain::Wall));
    }
    o.visible.push(Visible::cell((4, 0), Terrain::Exit));
    o.visible.push(Visible::passage((5, 0)));
    pile(&mut o, (5, 0), Resource::Coins, 5);
    pile(&mut o, (1, 0), Resource::Cheese, 1);
    let mut w = WorldModel::default();
    let d = w.step(o, none).unwrap();
    for k in [Kind::Exit, Kind::Frontier, Kind::Coins] {
        assert!(option(&d, k).is_none())
    }
    assert_eq!(d.details[0].onward, Onward::NoKnownRoute);
    assert!(d.state.options[0].onward > d.state.remaining);
}
#[test]
fn revisiting_removes_only_visible_items_and_tracks_freshness() {
    let mut o = row(4, 3);
    pile(&mut o, (2, 0), Resource::Coins, 4);
    o.visible[3].bag = true;
    let mut w = WorldModel::default();
    w.step(o, none).unwrap();
    let mut o = frame(5);
    o.visible.push(Visible::passage((2, 0)));
    let d = w.step(o, none).unwrap();
    assert!(w.resources((2, 0)).is_none());
    let b = option(&d, Kind::Bag).unwrap();
    assert_eq!((b.amount, b.age), (0, 1));
    assert!(w.bag((3, 0)).unwrap().confidence(5) < 1.);
    let mut o = frame(6);
    o.visible.push(Visible::passage((3, 0)));
    w.step(o, none).unwrap();
    assert!(w.bag((3, 0)).is_none());
}
#[test]
fn wall_both_ways_and_replanning_from_actual_endpoint() {
    let mut w = WorldModel::default();
    let mut o = row(1, 7);
    pile(&mut o, (7, 0), Resource::Coins, 1);
    let d = w.step(o, pick(Kind::Coins)).unwrap();
    assert_eq!(d.orders[0].expected_endpoint, (5, 0));
    let mut o = frame(2);
    o.mice[0].mouse.pos = (2, 0); // collision shortened walk; no wall evidence
    let d = w.step(o, pick(Kind::Coins)).unwrap();
    assert_eq!(
        d.orders[0].action,
        Action::Move((3..=7).map(|x| (x, 0)).collect())
    );
    let mut o = frame(3);
    o.moves.push(MoveEvidence {
        turn: 2,
        crossed: vec![],
        confirmed_wall: Some((3, 0)),
    });
    assert!(option(&w.step(o, none).unwrap(), Kind::Coins).is_none());
    assert_eq!(w.geometry((3, 0)).unwrap().source, Source::Movement);
    let mut o = frame(4);
    o.visible.push(Visible::passage((3, 0)));
    assert!(option(&w.step(o, none).unwrap(), Kind::Coins).is_some());
    let mut o = frame(5);
    o.moves.push(MoveEvidence {
        turn: 2,
        crossed: vec![],
        confirmed_wall: Some((3, 0)),
    });
    w.step(o, none).unwrap();
    assert_eq!(w.terrain((3, 0)), Terrain::Floor);
}
#[test]
fn expedition_keeps_world_round_retires_it_duplicates_do_nothing() {
    let mut w = WorldModel::default();
    let mut o = row(8, 3);
    o.visible[3].bag = true;
    w.step(o, none).unwrap();
    assert_eq!(
        w.step(frame(8), |_| panic!()).unwrap_err(),
        Ignored::Duplicate
    );
    assert_eq!(w.step(frame(7), |_| panic!()).unwrap_err(), Ignored::Late);
    let mut o = frame(9);
    o.trip_id = "2".into();
    w.step(o, none).unwrap();
    assert_eq!(w.bag((3, 0)).unwrap().age(9), 1);
    let mut o = frame(1);
    o.round_id = "B".into();
    w.step(o, none).unwrap();
    assert_eq!(w.terrain((3, 0)), Terrain::Unknown);
    assert!(w.bag((3, 0)).is_none());
    assert_eq!(
        w.step(frame(100), |_| panic!()).unwrap_err(),
        Ignored::RetiredRound
    );
}
#[test]
fn trap_cooldown_n_plus_six_and_path_truncation() {
    let mut w = WorldModel::default();
    let mut o = row(15, 5);
    pile(&mut o, (5, 0), Resource::Coins, 1);
    o.triggers.push(Trigger {
        pos: (2, 0),
        turn: 10,
        trap: Stationary::Hatch,
    });
    let safe = w.step(o, pick(Kind::Coins)).unwrap();
    assert!(!w.trap_active((2, 0), 15));
    assert!(w.trap_active((2, 0), 16));
    assert_eq!(safe.orders[0].expected_endpoint, (5, 0));
    let hazard = w.step(frame(16), pick(Kind::Coins)).unwrap();
    assert_eq!(hazard.orders[0].expected_endpoint, (2, 0));
    let p = option(&hazard, Kind::Coins).unwrap();
    assert_eq!(p.turns, 2);
    assert!(p.risk > option(&safe, Kind::Coins).unwrap().risk);
    let mut w = WorldModel::default();
    let mut o = row(15, 7);
    pile(&mut o, (7, 0), Resource::Coins, 1);
    o.triggers.push(Trigger {
        pos: (6, 0),
        turn: 10,
        trap: Stationary::Teleport,
    });
    assert!(option(&w.step(o, none).unwrap(), Kind::Coins).is_none()); // active by the arrival turn
}
#[test]
fn ball_sweeps_across_intermediate_cell_and_bounces() {
    let mut o = row(10, 4);
    pile(&mut o, (4, 0), Resource::Coins, 1);
    for y in -2..=2 {
        o.visible.push(Visible::passage((2, y)));
    }
    o.visible.push(Visible::cell((2, -3), Terrain::Wall));
    let safe = WorldModel::default().step(o.clone(), none).unwrap(); // duplicate floor at (2,0) harmless
    o.balls.push(Ball {
        id: "ball".into(),
        pos: (2, -2),
        direction: Some(Dir::Up),
    });
    let risky = WorldModel::default().step(o, none).unwrap();
    assert!(
        option(&risky, Kind::Coins).unwrap().risk > option(&safe, Kind::Coins).unwrap().risk + 0.2
    );
}
#[test]
fn pickup_at_endpoint_and_boots_change_return_time() {
    let mut o = row(1, 12);
    o.visible[12].terrain = Terrain::Exit;
    o.visible[12].unlabelled = false;
    pile(&mut o, (6, 0), Resource::Boots, 1);
    pile(&mut o, (6, 0), Resource::Cheese, 2);
    pile(&mut o, (3, 0), Resource::Coins, 2);
    let d = WorldModel::default().step(o, pick(Kind::Boots)).unwrap();
    let b = option(&d, Kind::Boots).unwrap();
    assert_eq!((b.turns, b.onward), (2, 1));
    assert_eq!(option(&d, Kind::Cheese).unwrap().onward, 2);
    assert_eq!(d.orders[0].expected_endpoint, (5, 0));
    assert_eq!(option(&d, Kind::Coins).unwrap().amount, 2);
}
#[test]
fn two_mice_share_exit_and_can_cross_occupied_cells() {
    let mut o = row(1, 6);
    o.mice.push(ally("two", (2, 0)));
    o.visible[4] = Visible::cell((4, 0), Terrain::Exit);
    let d = WorldModel::default()
        .step(o, |s| Plan {
            choices: s
                .options
                .iter()
                .enumerate()
                .filter(|(_, p)| p.kind == Kind::Exit)
                .map(|(i, _)| i)
                .collect(),
            utility: 1.,
        })
        .unwrap();
    assert_eq!(d.orders[1].expected_endpoint, (4, 0));
    assert_eq!(
        d.orders[0].action,
        Action::Move(vec![(1, 0), (2, 0), (3, 0)])
    );
}
#[test]
fn spawn_edges_directed_and_crossed_tiles_do_not_reveal_contents() {
    let mut o = row(1, 5);
    o.mice[0].mouse.pos = (3, 0);
    o.visible[1] = Visible::cell((1, 0), Terrain::Spawn);
    pile(&mut o, (0, 0), Resource::Cheese, 1);
    pile(&mut o, (4, 0), Resource::Coins, 4);
    let mut w = WorldModel::default();
    assert!(option(&w.step(o, none).unwrap(), Kind::Cheese).is_none());
    let mut o = frame(2);
    o.mice[0].mouse.pos = (1, 0);
    o.moves.push(MoveEvidence {
        turn: 1,
        crossed: vec![(4, 0)],
        confirmed_wall: None,
    });
    let d = w.step(o, pick(Kind::Coins)).unwrap();
    assert_eq!(d.orders[0].expected_endpoint, (4, 0));
    assert_eq!(option(&d, Kind::Coins).unwrap().age, 1);
    assert_eq!(w.terrain((1, 0)), Terrain::Spawn);
}
fn enemy(p: Pos) -> Enemy {
    Enemy {
        id: "E".into(),
        pos: p,
        facing: Dir::Left,
        hp: 100,
        coins: 3,
        seen_by: vec!["one".into()],
        immune: Some(false),
    }
}
#[test]
fn dash_needs_personal_sight_facing_range_resource_and_cooldown() {
    let mut o = row(5, 10);
    o.enemies.push(enemy((10, 0)));
    let decide = |o: Observation| WorldModel::default().step(o, pick(Kind::Enemy)).unwrap();
    assert!(matches!(
        decide(o.clone()).orders[0].action,
        Action::Move(_)
    )); // no cheese for nine steps
    o.mice[0].mouse.cheese = 1;
    let dash = decide(o.clone());
    assert_eq!(dash.orders[0].expected_endpoint, (9, 0));
    assert_eq!(
        dash.orders[0].action,
        Action::Dash {
            target: "E".into(),
            path: (1..=10).map(|x| (x, 0)).collect(),
            boost: true
        }
    );
    for case in 0..4 {
        let mut o = o.clone();
        match case {
            0 => o.mice[0].dash_ready = None,
            1 => o.enemies[0].seen_by.clear(),
            2 => o.mice[0].facing = Dir::Up,
            _ => o.enemies[0].immune = Some(true),
        }
        assert!(!matches!(decide(o).orders[0].action, Action::Dash { .. }));
    }
    let mut w = WorldModel::default();
    w.step(o, none).unwrap();
    assert!(option(&w.step(frame(6), none).unwrap(), Kind::Enemy).is_none());
    assert_eq!(w.enemy("E").unwrap().age(6), 1);
}
#[test]
fn short_dash_target_is_a_marker_even_at_zero_steps() {
    let mut o = row(1, 1);
    o.enemies.push(enemy((1, 0)));
    let d = WorldModel::default().step(o, pick(Kind::Enemy)).unwrap();
    assert_eq!(d.orders[0].expected_endpoint, (0, 0));
    assert_eq!(
        d.orders[0].action,
        Action::Dash {
            target: "E".into(),
            path: vec![(1, 0)],
            boost: false
        }
    );
}
#[test]
fn inferred_circle_is_never_an_exit() {
    let mut w = WorldModel::default();
    for (i, p) in [(1040, -200), (1000, -160), (960, -200)]
        .into_iter()
        .enumerate()
    {
        let mut o = frame(i as i32);
        o.trip_id = i.to_string();
        o.spawn_anchor = Some(p);
        o.mice[0].mouse.pos = p;
        w.step(o, none).unwrap();
    }
    let ((x, y), r) = w.center_hint().unwrap();
    assert!((x - 1000.).abs() + (y + 200.).abs() + (r - 40.).abs() < 1e-8);
    assert_eq!(w.exit(), None);
    assert_eq!(w.terrain((1000, -200)), Terrain::Unknown);
}
#[test]
fn indistinguishable_worlds_produce_identical_options_and_orders() {
    // Two simulated worlds disagree on everything outside the endpoint mask.
    // The test adapter is the only holder of these maps.
    fn project(hidden: &[Terrain]) -> Observation {
        let mut o = frame(3);
        for x in 0..3 {
            o.visible.push(Visible::cell((x, 0), hidden[x as usize]));
        }
        o
    }
    let a = [
        Terrain::Floor,
        Terrain::Floor,
        Terrain::Floor,
        Terrain::Exit,
        Terrain::Wall,
    ];
    let b = [
        Terrain::Floor,
        Terrain::Floor,
        Terrain::Floor,
        Terrain::Wall,
        Terrain::Floor,
    ];
    let run = |map: &[Terrain]| {
        let mut w = WorldModel::default();
        let d = w.step(project(map), pick(Kind::Frontier)).unwrap();
        assert_eq!(w.terrain((3, 0)), Terrain::Unknown);
        format!("{:?}", d)
    };
    assert_eq!(run(&a), run(&b));
}

#[test]
#[ignore = "release timing benchmark, run explicitly with --release --ignored --nocapture"]
fn benchmark_ten_mice() {
    use std::{hint::black_box, time::Instant};
    let mut w = WorldModel::default();
    // Replay strips of previously observed geometry, never pass a full
    // simulator board. Interior holes and the unexplored exterior stay unknown.
    for y in 0..32 {
        let mut o = frame(y);
        o.mice.clear();
        for x in 0..48 {
            if (x % 13 == 9 || x % 13 == 10) && y % 9 > 5 {
                continue;
            }
            let wall = x % 8 == 4 && y % 7 != 2;
            let mut v = Visible::cell((x, y), if wall { Terrain::Wall } else { Terrain::Floor });
            if !wall && (x + 3 * y) % 43 == 1 {
                v.loot.push((Resource::Coins, 3));
            }
            o.visible.push(v);
        }
        w.observe(o).unwrap();
    }
    let remembered = w.tiles.len();
    let mut times = vec![];
    let mut counts = vec![];
    for sample in 0..36 {
        let mut o = frame(32 + sample);
        o.mice = (0..10)
            .map(|i| ally(&format!("m{i}"), (i * 4, 2)))
            .collect();
        for a in &o.mice {
            o.visible.push(Visible::passage(a.mouse.pos))
        }
        o.visible.push(Visible::cell((47, 31), Terrain::Exit));
        o.balls.push(Ball {
            id: "B".into(),
            pos: (20, 2),
            direction: Some(Dir::Right),
        });
        o.enemies.push(enemy((30, 2)));
        o.enemies[0].seen_by = vec!["m7".into()];
        o.visible.push(Visible::passage((30, 2)));
        o.triggers.push(Trigger {
            pos: (23, 2),
            turn: 30,
            trap: Stationary::Hatch,
        });
        let start = Instant::now();
        let d = black_box(w.step(o, crate::hybrid::analyze).unwrap());
        let micros = start.elapsed().as_micros();
        assert_eq!(d.orders.len(), 10);
        if sample >= 6 {
            times.push(micros);
            counts.push(d.state.options.len());
        }
    }
    times.sort_unstable();
    counts.sort_unstable();
    println!("remembered={remembered}, mice=10, options={}..{}, samples={}, p50={} us p95={} us max={} us",counts[0],counts.last().unwrap(),times.len(),times[14],times[28],times.last().unwrap());
}

#[test]
fn rearming_trap_underfoot_and_fatal_hatches_have_no_promised_route() {
    for trap in [Stationary::Hatch, Stationary::Teleport] {
        let mut o = row(15, 7);
        pile(&mut o, (7, 0), Resource::Coins, 1);
        o.triggers.push(Trigger {
            pos: (5, 0),
            turn: 10,
            trap,
        });
        let mut w = WorldModel::default();
        assert!(option(&w.step(o, none).unwrap(), Kind::Coins).is_none());
        let mut o = frame(16);
        o.mice[0].mouse.pos = (5, 0);
        let d = w.step(o, pick(Kind::Coins)).unwrap();
        assert_eq!(d.orders[0].action, Action::Wait);
    }
    let mut o = row(16, 6);
    pile(&mut o, (6, 0), Resource::Coins, 1);
    for x in [2, 4] {
        o.triggers.push(Trigger {
            pos: (x, 0),
            turn: 9,
            trap: Stationary::Hatch,
        });
    }
    assert!(option(
        &WorldModel::default().step(o.clone(), none).unwrap(),
        Kind::Coins
    )
    .is_none());
    o.mice[0].mouse.cap = true;
    let d = WorldModel::default().step(o, none).unwrap();
    assert_eq!(option(&d, Kind::Coins).unwrap().turns, 3);
}

#[test]
fn actual_look_changes_view_only_when_server_reports_it() {
    let mut o = frame(5);
    o.mice[0].facing = Dir::Left;
    for p in [(-1, 0), (0, 1), (0, -1), (-1, 1), (-1, -1)] {
        o.visible.push(Visible::cell(p, Terrain::Wall));
    }
    let mut w = WorldModel::default();
    let d = w.step(o, pick(Kind::Frontier)).unwrap();
    assert_eq!(d.orders[0].action, Action::Turn(Dir::Right));
    assert_eq!(w.terrain((1, 0)), Terrain::Unknown);
    let mut o = row(6, 1);
    pile(&mut o, (1, 0), Resource::Cheese, 1);
    let d = w.step(o, pick(Kind::Cheese)).unwrap();
    assert_eq!(d.orders[0].expected_endpoint, (1, 0));
}
#[test]
fn independent_scouts_discount_overlapping_end_views() {
    let mut o = row(4, 8);
    o.mice.push(ally("two", (0, 0)));
    let d = WorldModel::default().step(o, none).unwrap();
    let f = d
        .state
        .options
        .iter()
        .find(|v| v.kind == Kind::Frontier && v.mouse == 0)
        .unwrap();
    let second = d
        .state
        .options
        .iter()
        .find(|v| v.kind == Kind::Frontier && v.mouse == 1 && v.target == f.target)
        .unwrap();
    assert!(second.amount < f.amount);
}
#[test]
fn blocked_dash_is_withdrawn_before_ordinary_movement() {
    let mut o = row(4, 5);
    o.enemies.push(enemy((5, 0)));
    o.mice.push(ally("two", (4, 0)));
    pile(&mut o, (2, 0), Resource::Coins, 1);
    let d = WorldModel::default()
        .step(o, |s| Plan {
            choices: s
                .options
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    (v.kind, v.mouse) == (Kind::Enemy, 0) || (v.kind, v.mouse) == (Kind::Coins, 1)
                })
                .map(|(i, _)| i)
                .collect(),
            utility: 1.,
        })
        .unwrap();
    assert!(matches!(
        d.details[d.orders[0].choice.unwrap()].engagement,
        Some(Engagement::Dash { .. })
    ));
    assert_eq!(d.orders[0].action, Action::Wait);
    assert_eq!(d.orders[1].expected_endpoint, (2, 0));
}
#[test]
fn evacuation_report_and_spawn_rejection_do_not_erase_unseen_loot() {
    let mut o = row(1, 5);
    pile(&mut o, (5, 0), Resource::Coins, 2);
    let mut w = WorldModel::default();
    w.step(o, none).unwrap();
    let mut o = frame(2);
    o.landmarks = vec![
        LandmarkReport {
            pos: (2, 0),
            turn: 1,
            landmark: Landmark::Spawn,
        },
        LandmarkReport {
            pos: (5, 0),
            turn: 1,
            landmark: Landmark::Exit,
        },
    ];
    let d = w.step(o, none).unwrap();
    assert_eq!(w.exit(), Some((5, 0)));
    assert!(w.resources((5, 0)).is_some());
    assert!(option(&d, Kind::Exit).is_none());
}

#[test]
fn hybrid_drives_full_loop_from_exploration_to_evacuation() {
    let mut w = WorldModel::default();
    let mut o = row(1, 4);
    for x in -1..=4 {
        for y in [-1, 1] {
            o.visible.push(Visible::cell((x, y), Terrain::Wall));
        }
    }
    o.visible.push(Visible::cell((-1, 0), Terrain::Wall));
    let scout = w.step(o, crate::hybrid::analyze).unwrap();
    assert_eq!(scout.orders[0].expected_endpoint, (4, 0));
    // The next actual view, not the predicted FOV, identifies the exit.
    let mut o = frame(2);
    o.mice[0].mouse.pos = (4, 0);
    o.mice[0].mouse.coins = 5;
    o.visible = vec![
        Visible::passage((4, 0)),
        Visible::cell((5, 0), Terrain::Exit),
    ];
    let bank = w.step(o, crate::hybrid::analyze).unwrap();
    let i = bank.orders[0].choice.unwrap();
    assert_eq!(bank.state.options[i].kind, Kind::Exit);
    assert_eq!(bank.orders[0].action, Action::Move(vec![(5, 0)]));
    assert_eq!(bank.state.options[i].onward, 0);
}

#[test]
fn plain_vision_refreshes_passability_but_not_exit_evidence() {
    let mut w = WorldModel::default();
    w.step(row(4, 4), none).unwrap();
    let mut later = row(6, 4);
    later.landmarks.push(LandmarkReport {
        pos: (4, 0),
        turn: 3,
        landmark: Landmark::Exit,
    });
    let d = w.step(later, none).unwrap();
    assert_eq!(option(&d, Kind::Exit).unwrap().age, 3);
    assert_eq!(w.classification((4, 0)).unwrap().source, Source::Outcome);
    assert_eq!(w.geometry((4, 0)).unwrap().turn, 6);
}
