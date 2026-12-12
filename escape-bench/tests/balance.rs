use escape_bench::{
    api::{Arena, Command, MouseDto},
    customs_genome::Genome,
    customs_v2::CustomsV2,
    engine::World,
    map::generate,
    model::Rng,
    obs::observe,
    params::{Params, CURRENT_BALANCE},
};
use serde_json::{from_value, json, to_value};
use std::collections::HashSet;

#[test]
fn seven_spawn_on_separate_cells_and_receive_valid_orders() {
    let p = Params::profile(CURRENT_BALANCE).unwrap();
    let side = p.map_size;
    let g = generate(&p, &mut Rng::new(78));
    let mut w = World::new(p, g.grid, 11, "balance".into());
    let t = w.add_team("test", "test");
    assert!(w.spawn(t));
    w.refresh_vision();
    let a = observe(&w, t);
    assert_eq!(a.mice.len(), 7);
    assert_eq!(
        a.mice
            .iter()
            .map(|m| m.position)
            .collect::<HashSet<_>>()
            .len(),
        7
    );
    let mut bot = CustomsV2::with_genome(Genome::default());
    let order = bot.decide(&a, Some([side; 2]));
    assert!(!order.recall);
    assert_eq!(
        order
            .mice
            .iter()
            .map(|m| &m.id)
            .collect::<HashSet<_>>()
            .len(),
        7
    );
    let (reply, cmd) = w.submit(
        t,
        &Command {
            mice: order.mice,
            ..Default::default()
        },
    );
    assert!(reply.errors.is_empty(), "{:?}", reply.errors);
    w.step(&[cmd]);
    assert!(w.teams[t].last_moves.iter().all(|m| m.reason != "invalid"));
}

#[test]
fn immune_gate_is_personal_and_keeps_finishes_and_legacy_genomes() {
    let mut genes = to_value(Genome::default()).unwrap();
    genes.as_object_mut().unwrap().remove("immune_min_damage");
    assert_eq!(
        from_value::<Genome>(genes.clone()).unwrap(),
        Genome::default()
    );
    genes["immune_min_damage"] = json!(52);
    assert!(from_value::<Genome>(genes.clone()).is_err());
    genes["immune_min_damage"] = json!(30);
    let tuned = from_value::<Genome>(genes).unwrap();
    let attack = |immune, hp, enemy_immune, genome| {
        let a = Arena {
            mice: vec![MouseDto {
                id: "m".into(),
                hp: 100,
                position: [411, 18],
                facing: "right".into(),
                immunity_turns: immune,
                ..Default::default()
            }],
            enemy: vec![MouseDto {
                id: "e".into(),
                hp,
                position: [412, 18],
                facing: "left".into(),
                seen_by: Some(vec!["m".into()]),
                immunity_turns: enemy_immune,
                ..Default::default()
            }],
            cells: vec![[411, 18], [412, 18]],
            ..Default::default()
        };
        CustomsV2::with_genome(genome)
            .decide(&a, Some([823; 2]))
            .mice
            .iter()
            .any(|m| m.target.is_some())
    };
    assert!(attack(7, 100, 0, Genome::default()));
    assert!(!attack(7, 100, 0, tuned));
    assert!(attack(7, 20, 0, tuned));
    assert!(attack(0, 100, 0, tuned));
    assert!(!attack(0, 20, 7, tuned));
}
