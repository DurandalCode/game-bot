//! Checks taken from the examples and statements in the published rules.
use escape_bench::api::MouseCmd;
use escape_bench::engine::{TeamCmd, World};
use escape_bench::map::Grid;
use escape_bench::model::*;
use escape_bench::params::Params;

fn open_world(n: i32) -> World {
    let mut tiles = vec![Tile::Floor; (n * n) as usize];
    for i in 0..n {
        for (x, y) in [(i, 0), (i, n - 1), (0, i), (n - 1, i)] {
            tiles[(y * n + x) as usize] = Tile::Wall;
        }
    }
    let g = Grid {
        w: n,
        h: n,
        tiles,
        center: (n - 2, n - 2),
        radius: n / 2,
        outer_ring: -10,
        mid_ring: -10,
        spawns: vec![],
    };
    let mut w = World::new(Params::default(), g, 3, "t".into());
    w.full = false;
    w.add_team("a", "a");
    w.add_team("b", "b");
    w
}

fn put(w: &mut World, team: usize, id: &str, pos: Pos, facing: Dir) -> usize {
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

fn mv(id: &str, path: &[Pos]) -> MouseCmd {
    MouseCmd {
        id: id.into(),
        path: Some(path.iter().map(|q| [q.0, q.1]).collect()),
        ..Default::default()
    }
}

fn run(w: &mut World, a: Vec<MouseCmd>, b: Vec<MouseCmd>) {
    w.refresh_vision();
    w.step(&[
        Some(TeamCmd {
            recall: false,
            mice: a,
        }),
        Some(TeamCmd {
            recall: false,
            mice: b,
        }),
    ]);
}

#[test]
fn audit_recall_dash() {
    let mut w = open_world(16);
    put(&mut w, 0, "a", (5, 5), Dir::Right);
    let t = put(&mut w, 1, "t", (6, 5), Dir::Right);
    w.refresh_vision();
    let mut c = mv("a", &[(6, 5)]);
    c.target = Some("t".into());
    w.step(&[
        Some(TeamCmd {
            recall: true,
            mice: vec![c],
        }),
        None,
    ]);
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
    run(
        &mut w,
        vec![mv("a", &[(3, 5), (4, 5), (5, 5), (6, 5), (7, 5)])],
        vec![],
    );
    assert_eq!(w.mice[a].trail, vec![(4, 5), (5, 5), (6, 5), (7, 5)]);
}
#[test]
fn audit_shadow_reopens_passage() {
    use escape_bench::{api::Arena, shadow::*};
    let mut m = Memory::default();
    let mut a = Arena {
        round_id: "A".into(),
        walls: vec![[5, 5]],
        ..Default::default()
    };
    m.absorb(&a);
    a.turn_no += 1;
    a.walls.clear();
    a.cells = vec![[5, 5]];
    m.absorb(&a);
    assert_eq!(
        world_from(&a, &m, &Params::default()).grid.tile((5, 5)),
        Tile::Floor
    );
}
#[test]
fn audit_shadow_unknown() {
    use escape_bench::{api::Arena, shadow::*};
    let mut m = Memory::default();
    let a = Arena {
        round_id: "A".into(),
        cells: vec![[5, 5]],
        ..Default::default()
    };
    m.absorb(&a);
    assert!(!escape_bench::valid::bfs_tree(
        &world_from(&a, &m, &Params::default()),
        (5, 5),
        3,
        false
    )
    .contains_key(&(7, 5)));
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
            cmds[team]
                .as_mut()
                .unwrap()
                .mice
                .push(mv(&id, &[(i + 1, 5)]));
        }
    }
    w.refresh_vision();
    w.step(&cmds);
    let unique: std::collections::HashSet<_> = w.mice.iter().map(|m| m.pos).collect();
    assert_eq!(unique.len(), 68);
}
