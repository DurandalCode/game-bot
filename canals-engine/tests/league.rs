use canals_engine::bots::SimpleBot;
use canals_engine::engine::Engine;
use canals_engine::rules::CanalsRules;
use canals_engine::scenario::Scenario;

#[test]
fn local_views_and_unlogged_ticks_preserve_bot_actions_and_settlement() {
    let mut full_bots = SimpleBot::roster(11);
    let mut local_bots = SimpleBot::roster(11);
    let scenario = Scenario::generated(
        71,
        24,
        18,
        full_bots.iter().map(|bot| bot.name.clone()).collect(),
        180,
        true,
    );
    let rules = CanalsRules {
        p: scenario.params.clone(),
    };
    let mut full = Engine::new(
        scenario.clone(),
        Box::new(CanalsRules {
            p: rules.p.clone(),
        }),
        "logical",
    );
    let mut local = Engine::new(scenario, Box::new(rules), "logical");

    while !full.finished() {
        let local_plans: Vec<_> = local
            .observe_local_bots()
            .iter()
            .zip(&mut local_bots)
            .map(|(observation, bot)| Some(bot.plan(observation)))
            .collect();
        let full_plans: Vec<_> = full_bots
            .iter_mut()
            .enumerate()
            .map(|(i, bot)| Some(bot.plan(&full.observe(i))))
            .collect();
        assert_eq!(local_plans, full_plans);

        full.step(&full_plans, &[], (0.0, 0.0));
        local.step_unlogged(&local_plans);
        assert_eq!(local.world.points, full.world.points);
        assert_eq!(local.world.charge, full.world.charge);
        assert_eq!(local.world.relay_counts(), full.world.relay_counts());
    }
    assert!(local.log.frames.is_empty());
    assert_eq!(full.log.frames.len(), 180);
}
