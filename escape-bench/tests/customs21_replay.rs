//! Replay two complete training rounds, never credit kills to counterfactual moves.
use escape_bench::{
    api::{Arena, MouseCmd},
    customs_v2::{CustomsV2, Variant},
    engine::TeamCmd,
    model::Dir,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
};

#[derive(Deserialize)]
struct Turn {
    event: String,
    observation: Option<Arena>,
    action: Option<String>,
}

fn attacks(orders: &[MouseCmd]) -> BTreeMap<&str, &str> {
    orders
        .iter()
        .filter_map(|m| Some((m.id.as_str(), m.target.as_deref()?)))
        .collect()
}

fn different(a: &TeamCmd, b: &TeamCmd) -> bool {
    a.recall != b.recall || a.mice != b.mice
}

#[test]
#[ignore = "reads the local training journal specified by ESCAPE_JOURNAL"]
fn training_rounds_20_21() {
    let file = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let mut bots: [CustomsV2; 5] = Default::default();
    let mut frames = 0;
    let mut base_attacks = 0;
    let mut new_attacks = 0;
    let mut new_finishes = 0;
    let mut lead_changes = 0;
    let mut guard_changes = 0;
    let mut case_checked = false;
    for line in BufReader::new(file).lines() {
        let line = line.unwrap();
        if !line.contains("18529-a773f4") && !line.contains("18530-9d16a8") {
            continue;
        }
        let r: Turn = serde_json::from_str(&line).unwrap();
        if r.event != "turn" {
            continue;
        }
        let a = r.observation.unwrap();
        let size = Some([823; 2]);
        let base = bots[0].decide(&a, size);
        let full = bots[1].run(&a, size, Variant::Customs21);
        let core = bots[2].run(&a, size, Variant::Core21);
        let lead = bots[3].run(&a, size, Variant::Lead21);
        let guard = bots[4].run(&a, size, Variant::Guard21);
        let original: Vec<MouseCmd> = match r.action.as_deref() {
            Some(s) if s.starts_with('{') => {
                serde_json::from_str::<escape_bench::api::Command>(s)
                    .unwrap()
                    .mice
            }
            _ => vec![],
        };
        let old = attacks(&base.mice);
        let new = attacks(&full.mice);
        assert_eq!(attacks(&original), old);
        frames += 1;
        base_attacks += old.len();
        new_attacks += new.len();
        lead_changes += usize::from(different(&core, &lead));
        guard_changes += usize::from(different(&core, &guard));
        for (actor, tid) in new {
            if old.values().any(|id| *id == tid) {
                continue;
            }
            let m = a.mice.iter().find(|m| m.id == actor).unwrap();
            let e = a.enemy.iter().find(|e| e.id == tid).unwrap();
            let d = Dir::parse(&m.facing).unwrap();
            let f = Dir::parse(&e.facing).unwrap();
            let dmg = if d == f {
                50
            } else if d == f.opposite() {
                20
            } else {
                30
            };
            if e.equipment.armor == 0 && dmg >= e.hp {
                new_finishes += 1;
                if a.round_id == "18530-9d16a8"
                    && a.turn_no == 44
                    && m.position == [641, 90]
                    && e.position == [641, 91]
                {
                    case_checked = true;
                }
            }
        }
    }
    println!("frames={frames} base_attacks={base_attacks} new_attacks={new_attacks} new_solo_finish_orders={new_finishes} frames_changed_by_lead={lead_changes} frames_changed_by_guard={guard_changes}");
    assert_eq!((frames, base_attacks), (1797, 815));
    assert!(lead_changes > 0 && guard_changes > 0 && case_checked);
}
