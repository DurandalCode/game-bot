//! Regressions that must hold in every profile.
//!
//! The teleport fix of the sol-selection-100 experiment
//! (escape-bench/results/sol-selection-100/teleport_repro.rs): a teleport
//! must treat every resolved endpoint of the turn as occupied, for normal
//! moves and for dashes, so two live mice never share a cell.
use crate::api::MouseCmd;
use crate::engine::{TeamCmd, World};
use crate::map::Grid;
use crate::model::{Dir, Mouse, StaticTrap, Tile, TrapKind};
use crate::params::Params;

fn corridor(p: Params, tiles: &[(i32, Tile)]) -> World {
    let mut grid = Grid { w: 7, h: 3, tiles: vec![Tile::Wall; 21], center: (6, 1), radius: 3, outer_ring: -1, mid_ring: -1, spawns: Vec::new() };
    for &(x, t) in tiles {
        grid.set((x, 1), t);
    }
    let mut w = World::new(p, grid, 1, "regression".into());
    w.full = false;
    w.traps.push(StaticTrap { pos: (2, 1), kind: TrapKind::Teleport, active_from: 0 });
    w
}

fn mouse(w: &mut World, id: &str, team: usize, x: i32, facing: Dir) {
    while w.teams.len() <= team {
        let n = w.teams.len();
        w.add_team(&format!("t{n}"), &format!("t{n}"));
    }
    w.mice.push(Mouse {
        id: id.into(),
        team,
        pos: (x, 1),
        facing,
        hp: 100,
        coins: 0,
        cheese: 0,
        eq: Default::default(),
        dash_ready_at: 0,
        immunity: 0,
        left_spawn: true,
        spawned_at: 0,
        alive: true,
        trail: vec![(x, 1)],
        distance: 0,
        ring_run: 0,
    });
}

fn order(id: &str, path: &[i32], target: Option<&str>) -> MouseCmd {
    MouseCmd { id: id.into(), path: Some(path.iter().map(|&x| [x, 1]).collect()), target: target.map(Into::into), ..Default::default() }
}

fn live_cells_are_unique(w: &World) {
    let cells: Vec<_> = w.mice.iter().filter(|m| m.alive).map(|m| m.pos).collect();
    let mut sorted = cells.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), cells.len(), "two live mice share a cell: {cells:?}");
}

fn profiles() -> [Params; 2] {
    [Params::local_123(), Params::test_server()]
}

#[test]
fn teleport_cannot_land_on_another_moves_resolved_endpoint() {
    for p in profiles() {
        // the repro of teleport_repro.rs: the only free cell near the trap is
        // the endpoint of the other mouse's move
        let mut w = corridor(p, &[(1, Tile::Spawn(0)), (2, Tile::Floor), (3, Tile::Spawn(1)), (4, Tile::Floor)]);
        w.coins.insert((4, 1), 5);
        mouse(&mut w, "a", 0, 1, Dir::Right);
        mouse(&mut w, "b", 1, 3, Dir::Right);
        w.refresh_vision();
        w.step(&[Some(TeamCmd { mice: vec![order("a", &[2], None)], recall: false }), Some(TeamCmd { mice: vec![order("b", &[4], None)], recall: false })]);
        assert_eq!((w.mice[0].pos, w.mice[1].pos, w.mice[0].coins, w.mice[1].coins), ((2, 1), (4, 1), 0, 5));
        live_cells_are_unique(&w);
    }
}

#[test]
fn teleport_cannot_land_on_another_dashs_resolved_endpoint() {
    for p in profiles() {
        // a dashes at c through the teleport on (2,1); b dashes at c from the
        // other side and stops on (4,1), the only other free cell
        let mut w = corridor(p, &[(1, Tile::Spawn(0)), (2, Tile::Floor), (3, Tile::Floor), (4, Tile::Floor), (5, Tile::Spawn(1))]);
        mouse(&mut w, "a", 0, 1, Dir::Right);
        mouse(&mut w, "b", 0, 5, Dir::Left);
        mouse(&mut w, "c", 1, 3, Dir::Up);
        w.refresh_vision();
        let dashes = TeamCmd { mice: vec![order("a", &[2, 3], Some("c")), order("b", &[4, 3], Some("c"))], recall: false };
        w.step(&[Some(dashes), Some(TeamCmd::default())]);
        let moves = &w.teams[0].last_moves;
        let a = moves.iter().find(|r| r.mouse_id == "a").unwrap();
        assert_eq!((a.action.as_str(), a.reason.as_str()), ("dash", "teleport"), "{moves:?}");
        assert_eq!((w.mice[0].pos, w.mice[1].pos), ((2, 1), (4, 1)));
        live_cells_are_unique(&w);
    }
}
