//! Bench strategies by name, behind one interface that sees only the team's
//! own observation (`Arena`, the /api/arena shape). Used by the `arena`
//! binary for ranked seats and for strategy rivals in the field. The
//! strategies themselves are unchanged; this is an adapter.
use crate::{
    api::Arena,
    tide::{Tide, Timing},
    caravan::Caravan,
    cartographer::Cartographer,
    economist::Economist,
    convoy::{Convoy, Style},
    courier::Courier,
    courier2::{BallRule, Courier2, Dispatch, Trail},
    customs_v2::{CustomsV2, Variant},
    engine::TeamCmd,
    hybrid::{Hybrid, Mode},
    navigator::tactics::{Customs, HitAndLoot},
    surveyor,
};

pub enum Bot {
    Tide(Box<Tide>),
    Switch24(Box<crate::switch24::Switch24>),
    Caravan(Box<Caravan>),
    Cartographer(Box<Cartographer>),
    Economist(Box<Economist>),
    Convoy(Box<Convoy>),
    Courier(Box<Courier>),
    Courier2(Box<Courier2>),
    Checkpoint(Variant, Box<CustomsV2>),
    Hybrid(Mode, Box<Hybrid>),
    Customs(Box<Customs>),
    HitAndLoot(Box<HitAndLoot>),
    Surveyor(Box<surveyor::Policy>),
}

/// Policies exposed through the observation-only experimental wire adapter.
pub const EXPERIMENTS: &[&str] = &[
    "cartographer", "caravan", "economist", "economist-pvp", "atlas-raid", "atlas-rescue",
    "tide-cash", "tide-finale", "tide-weak", "tide-paid", "tide-bank", "tide-early",
    "tide-route", "tide-supply", "tide-open", "tide-route310", "tide-open310", "tide-medic", "tide-shelter",
    "tide-trace", "tide-window", "tide-guide", "tide-screen", "tide-guard", "tide-near",
    "tide-freight25", "tide-first", "tide-rich", "tide-cache",
    "tide-stock", "tide-lane", "tide-march", "tide-drive", "tide-drive26",
    "tide-express",
    "tide-clinic", "tide-basket", "tide-column", "tide-sustain",
    "tide-prospect", "tide-topup", "tide-harvest", "tide-scout", "tide-shield", "tide-flex", "tide-reflect", "tide-pilot", "tide-porter", "tide-spacing", "tide-relief", "tide-chart", "tide-beacon", "tide-swing", "tide-rescue",
    "tide-cove", "tide-haven",
    "tide-ferry", "tide-late", "tide-orbit", "tide-freight", "tide-flow",
    "tide-cure", "tide-phase", "tide-peek", "tide-prism",
    "tide-relay", "tide-salvage", "tide-gate", "switch24", "adaptive",
];

/// Names accepted by `Bot::by_name`.
pub const NAMES: [&str; 115] = [
    "customs28", "customs27",
    "tide-open", "tide-route310", "tide-open310", "tide-medic", "tide-shelter",
    "tide-trace", "tide-window", "tide-guide", "tide-screen", "tide-guard", "tide-near",
    "tide-freight25", "tide-first", "tide-rich", "tide-cache",
    "tide-stock", "tide-lane", "tide-march", "tide-drive", "tide-drive26",
    "tide-express",
    "tide-clinic", "tide-basket", "tide-column", "tide-sustain",
    "tide-prospect", "tide-topup", "tide-harvest", "tide-scout", "tide-shield", "tide-flex", "tide-reflect", "tide-pilot", "tide-porter", "tide-spacing", "tide-relief", "tide-chart", "tide-beacon", "tide-swing", "tide-rescue",
    "tide-cove", "tide-haven",
    "tide-ferry", "tide-late", "tide-orbit", "tide-freight", "tide-flow",
    "tide-cure", "tide-phase", "tide-peek", "tide-prism",
    "tide-relay", "tide-salvage", "tide-gate", "switch24", "tide-route", "tide-supply", "tide-early", "tide-cash", "tide-finale",
    "tide-weak", "tide-paid", "tide-bank", "atlas-raid", "atlas-rescue",
    "customs25", "customs26",
    "customs24",
    "finish24", "cover24", "pivot24", "flank24", "joint24",
    "customs23",
    "tempo23", "recover23", "approach23", "all23",
    "customs22", "evade22", "support22", "immune22", "experiment-50", "all22",
    "cartographer", "caravan", "economist", "economist-pvp",
    "convoy", "convoy-fast", "convoy-pulse", "convoy-raid", "convoy-wave", "convoy-switch",
    "courier", "courier2",
    "customs2", "core21", "lead21", "guard21", "customs21", "pursuit", "traffic", "pack", "ring", "split", "adaptive", "rush",
    "research", "burst", "customs", "hit-and-loot", "surveyor",
];

impl Bot {
    pub fn by_name(name: &str) -> Option<Bot> {
        let speed = |policy| Some(Bot::Tide(Box::new(Tide::new(Timing::Speed(policy)))));
        let ball = |rule| Some(Bot::Tide(Box::new(Tide::new(Timing::Ball(rule)))));
        let cp = |v| Some(Bot::Checkpoint(v, Box::default()));
        let hy = |m| Some(Bot::Hybrid(m, Box::default()));
        if let Some(style) = Style::named(name) {
            return Some(Bot::Convoy(Box::new(Convoy::new(style))));
        }
        match name {
            "tide-medic" => Some(Bot::Tide(Box::new(Tide::new(Timing::Medic)))),
            "tide-shelter" => Some(Bot::Tide(Box::new(Tide::new(Timing::Shelter)))),
            "tide-relay" => Some(Bot::Tide(Box::new(Tide::new(Timing::Relay)))),
            "tide-salvage" => Some(Bot::Tide(Box::new(Tide::new(Timing::Salvage)))),
            "tide-window" => Some(Bot::Tide(Box::new(Tide::new(Timing::Window)))),
            "tide-guide" => Some(Bot::Tide(Box::new(Tide::new(Timing::Guide)))),
            "tide-cure" => ball(BallRule::Cure),
            "tide-phase" => ball(BallRule::Phase),
            "tide-peek" => ball(BallRule::Peek),
            "tide-prism" => ball(BallRule::Prism),
            "tide-orbit" => ball(BallRule::Orbit),
            "tide-freight25" => speed(Dispatch::Freight25),
            "tide-first" => speed(Dispatch::First),
            "tide-rich" => speed(Dispatch::Rich),
            "tide-cache" => speed(Dispatch::Cache),
            "tide-stock" => speed(Dispatch::Stock),
            "tide-lane" => speed(Dispatch::Lane),
            "tide-march" => speed(Dispatch::March),
            "tide-drive26" => Some(Bot::Tide(Box::new(Tide::new(Timing::Drive26)))),
            "tide-drive" => speed(Dispatch::Drive),
            "tide-express" => speed(Dispatch::Express),
            "tide-clinic" => speed(Dispatch::Clinic),
            "tide-basket" => speed(Dispatch::Basket),
            "tide-column" => speed(Dispatch::Column),
            "tide-sustain" => speed(Dispatch::Sustain),
            "tide-prospect" => speed(Dispatch::Prospect),
            "tide-harvest" => speed(Dispatch::Harvest),
            "tide-scout" => speed(Dispatch::Scout),
            "tide-shield" => speed(Dispatch::Shield),
            "tide-rescue" => Some(Bot::Tide(Box::new(Tide::new(Timing::Rescue)))),
            "tide-swing" => Some(Bot::Tide(Box::new(Tide::new(Timing::Swing)))),
            "tide-chart" => Some(Bot::Tide(Box::new(Tide::new(Timing::Chart)))),
            "tide-beacon" => Some(Bot::Tide(Box::new(Tide::new(Timing::Beacon)))),
            "tide-spacing" => Some(Bot::Tide(Box::new(Tide::new(Timing::Spacing)))),
            "tide-relief" => Some(Bot::Tide(Box::new(Tide::new(Timing::Relief)))),
            "tide-porter" => Some(Bot::Tide(Box::new(Tide::new(Timing::Porter)))),
            "tide-pilot" => Some(Bot::Tide(Box::new(Tide::new(Timing::Pilot)))),
            "tide-reflect" => Some(Bot::Tide(Box::new(Tide::new(Timing::Reflect)))),
            "tide-flex" => Some(Bot::Tide(Box::new(Tide::new(Timing::Flex)))),
            "tide-topup" => speed(Dispatch::Topup),
            "tide-cove" => speed(Dispatch::Cove),
            "tide-haven" => speed(Dispatch::Haven),
            "tide-freight" => ball(BallRule::Freight),
            "tide-flow" => ball(BallRule::Flow),
            "tide-ferry" => ball(BallRule::Ferry),
            "tide-late" => Some(Bot::Tide(Box::new(Tide::new(Timing::Late)))),
            "tide-near" => Some(Bot::Tide(Box::new(Tide::new(Timing::Near)))),
            "tide-guard" => Some(Bot::Tide(Box::new(Tide::new(Timing::Guard)))),
            "tide-screen" => Some(Bot::Tide(Box::new(Tide::new(Timing::Screen)))),
            "tide-trace" => Some(Bot::Tide(Box::new(Tide::new(Timing::Trace)))),
            "tide-gate" => Some(Bot::Tide(Box::new(Tide::new(Timing::Gate)))),
            "tide-open310" => Some(Bot::Tide(Box::new(Tide::new(Timing::Open310)))),
            "tide-route310" => Some(Bot::Tide(Box::new(Tide::new(Timing::Route310)))),
            "tide-open" => Some(Bot::Tide(Box::new(Tide::new(Timing::Open)))),
            "switch24" => Some(Bot::Switch24(Box::default())),
            "tide-route" => Some(Bot::Tide(Box::new(Tide::new(Timing::Route)))),
            "tide-supply" => Some(Bot::Tide(Box::new(Tide::new(Timing::Supply)))),
            "tide-early" => Some(Bot::Tide(Box::new(Tide::new(Timing::Early)))),
            "tide-cash" => Some(Bot::Tide(Box::new(Tide::new(Timing::Cash)))),
            "tide-finale" => Some(Bot::Tide(Box::new(Tide::new(Timing::Finale)))),
            "tide-weak" => Some(Bot::Tide(Box::new(Tide::new(Timing::Weak)))),
            "tide-paid" => Some(Bot::Tide(Box::new(Tide::new(Timing::UntilPaid)))),
            "tide-bank" => Some(Bot::Tide(Box::new(Tide::new(Timing::Bank)))),
            "atlas-raid" => Some(Bot::Cartographer(Box::new(Cartographer::trail(Trail::Raid)))),
            "atlas-rescue" => Some(Bot::Cartographer(Box::new(Cartographer::trail(Trail::Rescue)))),
            "cartographer" => Some(Bot::Cartographer(Box::default())),
            "caravan" => Some(Bot::Caravan(Box::default())),
            "economist" => Some(Bot::Economist(Box::default())),
            "economist-pvp" => Some(Bot::Checkpoint(
                Variant::Customs21, Box::new(Economist::pvp_control()),
            )),
            n if n.starts_with("m25-") => Some(Bot::Checkpoint(
                Variant::Customs21,
                Box::new(CustomsV2::trial25(n)?),
            )),
            "courier" => Some(Bot::Courier(Box::default())),
            "courier2" => Some(Bot::Courier2(Box::default())),
            "customs2" => cp(Variant::Customs2),
            "core21" => cp(Variant::Core21),
            "lead21" => cp(Variant::Lead21),
            "guard21" => cp(Variant::Guard21),
            "customs21" => cp(Variant::Customs21),
            "tempo23" | "recover23" | "approach23" | "all23" =>
                Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial23(name)?))),
            "finish24" | "cover24" | "pivot24" | "flank24" | "joint24" =>
                Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial24(name)?))),
            "customs24" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs24()))),
            "customs26" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs26()))),
            "customs28" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs28()))),
            "customs27" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs27()))),
            n if n.starts_with("m28-") => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial28(n)?))),
            n if n.starts_with("m27-") => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial27(n)?))),
            n if n.starts_with("m26-") => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial26(n)?))),
            "customs25" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs25()))),
            "customs23" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs23()))),
            "customs22" => Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::customs22()))),
            "evade22" | "support22" | "immune22" | "experiment-50" | "all22" =>
                Some(Bot::Checkpoint(Variant::Customs21, Box::new(CustomsV2::trial(name)?))),
            "pursuit" => cp(Variant::Pursuit),
            "traffic" => cp(Variant::Traffic),
            "pack" => hy(Mode::Pack),
            "ring" => hy(Mode::Ring),
            "split" => hy(Mode::Split),
            "adaptive" => hy(Mode::Adaptive),
            "rush" => hy(Mode::Rush),
            "research" => hy(Mode::Research),
            "burst" => hy(Mode::Burst),
            "customs" => Some(Bot::Customs(Box::default())),
            "hit-and-loot" => Some(Bot::HitAndLoot(Box::default())),
            "surveyor" => Some(Bot::Surveyor(Box::default())),
            _ => None,
        }
    }

    /// The team's command for this observation; `side` is the map size.
    pub fn decide(&mut self, a: &Arena, remaining: u32, side: i32) -> TeamCmd {
        match self {
            Bot::Switch24(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Tide(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Cartographer(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Caravan(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Economist(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Convoy(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Courier(bot) => bot.decide(a, [side; 2]),
            Bot::Courier2(bot) => bot.decide(a, [side; 2]),
            Bot::Checkpoint(v, b) => b.run_timed(a, Some([side; 2]), *v, remaining),
            Bot::Hybrid(m, b) => b.decide(a, remaining, side, *m),
            Bot::Customs(b) => b.decide(a, remaining),
            Bot::HitAndLoot(b) => b.decide(a, remaining),
            Bot::Surveyor(b) => b.decide(a, remaining),
        }
    }
}

#[test]
fn every_name_builds() {
    for n in NAMES {
        assert!(Bot::by_name(n).is_some(), "{n}");
    }
    assert!(Bot::by_name("nope").is_none());
}

#[test]
fn late_pvp_inherits_customs24_pivot() {
    use crate::api::MouseDto;
    let a = Arena {
        round_id: "r1".into(),
        turn_no: 898,
        mice: (0..7).map(|k| MouseDto {
            id: k.to_string(), position: [407 + k, 19], hp: 30,
            facing: "right".into(), dash_cooldown: 2, speed: 5, ..Default::default()
        }).collect(),
        cells: (15..=19).map(|y| [407, y]).collect(),
        enemy: vec![MouseDto {
            id: "e".into(), position: [407, 15], hp: 100,
            facing: "down".into(), ..Default::default()
        }],
        ..Default::default()
    };
    let facing = |name| Bot::by_name(name).unwrap().decide(&a, 2, 823).mice
        .into_iter().find(|m| m.id == "0").unwrap().facing;
    assert_ne!(facing("customs22").as_deref(), Some("up"));
    for name in ["customs24", "adaptive", "split", "economist", "economist-pvp",
                 "tide-route310", "tide-open310", "tide-gate", "tide-medic", "tide-shelter",
                 "tide-trace", "tide-window", "tide-guide", "tide-screen", "tide-guard", "tide-near",
                 "tide-ferry", "tide-late", "tide-orbit", "tide-freight", "tide-flow",
                 "tide-cure", "tide-phase", "tide-peek", "tide-prism",
                 "tide-relay", "tide-salvage",
                 "convoy", "tide-finale", "tide-early", "tide-open", "tide-route",
                 "tide-supply", "tide-weak", "tide-cash", "tide-bank", "tide-paid", "switch24"] {
        assert_eq!(facing(name).as_deref(), Some("up"), "{name}");
    }
}
