use escape_strategy::*;
use std::collections::HashSet;

#[test]
fn partial_observations_and_contested_targets() {
    for (name, analyze) in ANALYZERS {
        assert!(analyze(&State::default()).choices.is_empty(), "{name}");
        let mut s = State {
            remaining: 80,
            score: 1200,
            ..Default::default()
        };
        for i in 0..10 {
            s.mice.push(Mouse {
                id: i.to_string(),
                pos: (i, 0),
                hp: 100,
                coins: i % 6,
                ..Default::default()
            });
            s.options.push(OptionPath {
                mouse: i as usize,
                target: (i, 4),
                kind: Kind::Frontier,
                amount: 6,
                turns: 1,
                onward: 20,
                risk: 0.01,
                age: 0,
            });
        }
        assert!(
            !analyze(&s).choices.is_empty(),
            "{name} stalled without known exit"
        );
        for mouse in 0..10 {
            for (x, kind) in [Kind::Bag, Kind::Coins, Kind::Enemy, Kind::Exit]
                .into_iter()
                .enumerate()
            {
                s.options.push(OptionPath {
                    mouse,
                    target: (x as i32, 6),
                    kind,
                    amount: 4,
                    turns: 3,
                    onward: if kind == Kind::Exit { 0 } else { 10 },
                    risk: 0.02,
                    age: 0,
                });
            }
        }
        let plan = analyze(&s);
        assert!(plan.utility.is_finite(), "{name}");
        assert_eq!(plan.choices, analyze(&s).choices, "{name}");
        let (mut mice, mut targets) = (HashSet::new(), HashSet::new());
        for i in plan.choices {
            let o = &s.options[i];
            assert!(mice.insert(o.mouse), "{name}");
            assert!(
                matches!(o.kind, Kind::Exit | Kind::Enemy) || targets.insert(o.target),
                "{name}"
            );
        }
    }
}
