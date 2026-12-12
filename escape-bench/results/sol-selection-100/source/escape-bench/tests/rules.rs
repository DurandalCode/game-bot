//! Reproducers for the local rules engine. Run on every test invocation.
use escape_bench::{
    api::MouseCmd,
    engine::{TeamCmd, World},
    map::generate,
    model::*,
    obs::observe,
    params::Params,
};
fn setup() -> World {
    let p = Params {
        squad_size: 1,
        ..Default::default()
    };
    let g = generate(&p, &mut Rng::new(1));
    let mut w = World::new(p, g.grid, 1, "audit".into());
    for i in 0..2 {
        let t = w.add_team(&i.to_string(), "test");
        assert!(w.spawn(t));
    }
    for x in 5..=8 {
        w.grid.set((x, 5), Tile::Floor);
    }
    for (i, m) in w.mice.iter_mut().enumerate() {
        m.pos = (5 + 2 * i as i32, 5);
        m.facing = Dir::Right;
        m.left_spawn = true;
        m.immunity = 0;
    }
    w.refresh_vision();
    w
}
#[test]
fn exact_penalty() {
    let mut w = setup();
    w.teams[0].score = 140;
    w.teams[0].exp_lost = 10;
    w.finish();
    assert_eq!(w.teams[0].score, 133);
}
#[test]
fn hidden_bag() {
    let mut w = setup();
    w.bags.insert(
        (6, 5),
        Bag {
            coins: 1,
            cheese: 0,
            items: [0; 4],
        },
    );
    let a = observe(&w, 0);
    assert_eq!(a.bags.len(), 1);
    w.bags.get_mut(&(6, 5)).unwrap().coins = 5;
    assert_eq!(a.bags, observe(&w, 0).bags);
}
fn dash(trap: TrapKind) -> World {
    let mut w = setup();
    w.mice[0].cheese = 1;
    w.traps.push(StaticTrap {
        kind: trap,
        pos: (5, 5),
        active_from: 0,
    });
    let c = MouseCmd {
        id: w.mice[0].id.clone(),
        target: Some(w.mice[1].id.clone()),
        boost: true,
        path: Some(vec![[6, 5], [7, 5]]),
        ..Default::default()
    };
    w.step(&[
        Some(TeamCmd {
            mice: vec![c],
            recall: false,
        }),
        None,
    ]);
    w
}
#[test]
fn hatch_stops_dash() {
    let w = dash(TrapKind::Hatch);
    assert_eq!((w.mice[0].pos, w.mice[1].hp), ((5, 5), 100));
}
#[test]
fn teleport_cost() {
    let w = dash(TrapKind::Teleport);
    assert_eq!((w.mice[0].cheese, w.mice[0].dash_ready_at), (0, 4));
}
#[test]
fn exit_control() {
    let mut w = setup();
    w.grid.set((6, 5), Tile::Exit);
    w.mice[0].coins = 5;
    let c = MouseCmd {
        id: w.mice[0].id.clone(),
        path: Some(vec![[6, 5]]),
        ..Default::default()
    };
    w.step(&[
        Some(TeamCmd {
            mice: vec![c],
            recall: false,
        }),
        None,
    ]);
    assert_eq!((w.teams[0].score, w.teams[0].evacuated), (76, 1));
}
