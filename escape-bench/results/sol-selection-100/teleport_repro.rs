use escape_bench::{
    api::MouseCmd,
    engine::{TeamCmd, World},
    map::Grid,
    model::{Dir, Mouse, StaticTrap, Tile, TrapKind},
    params::Params,
};

#[test]
fn teleport_cannot_land_on_another_moves_resolved_endpoint() {
    let mut grid = Grid {
        w: 6,
        h: 3,
        tiles: vec![Tile::Wall; 18],
        center: (5, 1),
        radius: 3,
        outer_ring: -1,
        mid_ring: -1,
        spawns: Vec::new(),
    };
    for (x, tile) in [
        (1, Tile::Spawn(0)),
        (2, Tile::Floor),
        (3, Tile::Spawn(1)),
        (4, Tile::Floor),
    ] {
        grid.set((x, 1), tile);
    }
    let mut world = World::new(Params::default(), grid, 1, "test".into());
    world.full = false;
    world.traps.push(StaticTrap {
        pos: (2, 1),
        kind: TrapKind::Teleport,
        active_from: 0,
    });
    world.coins.insert((4, 1), 5);
    for (team, id, x) in [(0, "a", 1), (1, "b", 3)] {
        world.add_team(id, id);
        world.mice.push(Mouse {
            id: id.into(),
            team,
            pos: (x, 1),
            facing: Dir::Right,
            hp: 100,
            coins: 0,
            cheese: 0,
            eq: Default::default(),
            dash_ready_at: 0,
            immunity: 0,
            left_spawn: false,
            spawned_at: 0,
            alive: true,
            trail: vec![(x, 1)],
            distance: 0,
            ring_run: 0,
        });
    }
    world.refresh_vision();
    world.step(&[("a", 2), ("b", 4)].map(|(id, x)| {
        Some(TeamCmd {
            mice: vec![MouseCmd {
                id: id.into(),
                path: Some(vec![[x, 1]]),
                ..Default::default()
            }],
            recall: false,
        })
    }));
    assert_eq!(
        (
            world.mice[0].pos,
            world.mice[1].pos,
            world.mice[0].coins,
            world.mice[1].coins
        ),
        ((2, 1), (4, 1), 0, 5)
    );
}
