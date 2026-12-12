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
    courier2::{Courier2, Trail},
    customs_v2::{CustomsV2, Variant},
    engine::TeamCmd,
    hybrid::{Hybrid, Mode},
    navigator::tactics::{Customs, HitAndLoot},
    surveyor,
};

pub enum Bot {
    Tide(Box<Tide>),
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

/// Names accepted by `Bot::by_name`.
pub const NAMES: [&str; 53] = [
    "tide-cash", "tide-finale",
    "tide-weak", "tide-paid", "tide-bank", "atlas-raid", "atlas-rescue",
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
        let cp = |v| Some(Bot::Checkpoint(v, Box::default()));
        let hy = |m| Some(Bot::Hybrid(m, Box::default()));
        if let Some(style) = Style::named(name) {
            return Some(Bot::Convoy(Box::new(Convoy::new(style))));
        }
        match name {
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
            Bot::Tide(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Cartographer(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Caravan(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Economist(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Convoy(bot) => bot.decide(a, [side; 2], remaining),
            Bot::Courier(bot) => bot.decide(a, [side; 2]),
            Bot::Courier2(bot) => bot.decide(a, [side; 2]),
            Bot::Checkpoint(v, b) => b.run(a, Some([side; 2]), *v),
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
