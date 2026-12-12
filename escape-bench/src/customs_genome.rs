//! Tunable policy only. The server rules, visibility, map dimensions and
//! legality of a dash or recall are deliberately outside the search space.
use crate::model::Rng;
use serde::{Deserialize, Serialize};

// Keep the baseline, accepted JSON ranges and mutation bounds in one place.
// Only genes introduced after the pilot can be omitted from older snapshots.
macro_rules! genome {
    ($($(#[$attr:meta])* $name:ident: $default:literal in $lo:literal..=$hi:literal,)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
        #[serde(try_from = "Raw")]
        pub struct Genome { $(pub(crate) $name: u32,)+ }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw { $($(#[$attr])* $name: u32,)+ }

        impl TryFrom<Raw> for Genome {
            type Error = String;
            fn try_from(raw: Raw) -> Result<Self, String> {
                $(if !($lo..=$hi).contains(&raw.$name) {
                    return Err(format!("{} outside {}..={}", stringify!($name), $lo, $hi));
                })+
                Ok(Self { $($name: raw.$name,)+ })
            }
        }

        impl Default for Genome {
            fn default() -> Self {
                Self { $($name: $default,)+ }
            }
        }

        impl Genome {
            /// Uniform crossover followed by mutation of distinct loci.
            pub fn breed(self, other: Self, rng: &mut Rng, changes: usize) -> Self {
                let mut child = Self {
                    $($name: if rng.below(2) == 0 { self.$name } else { other.$name },)+
                };
                let mut loci = [ $((&mut child.$name, $lo, $hi),)+ ];
                rng.shuffle(&mut loci);
                for (value, lo, hi) in loci.into_iter().take(changes) {
                    // Draw uniformly from the range excluding the inherited allele.
                    let draw = lo + rng.below((hi - lo) as usize) as u32;
                    *value = draw + u32::from(draw >= *value);
                }
                child
            }
        }
    };
}

genome! {
    pursuers: 2 in 1..=4,
    chase_range: 14 in 6..=25,
    chase_hp: 50 in 20..=90,
    mark_turns: 4 in 1..=12,
    stand_off: 3 in 1..=8,
    lead_steps: 2 in 0..=5,
    floor_turns: 8 in 2..=50,
    evade_hp: 50 in 20..=90,
    risk_percent: 100 in 0..=400,
    min_damage: 0 in 0..=50,
    // Preserve personal immunity on cheap nonlethal attacks. 51 = lethal only.
    #[serde(default)]
    immune_min_damage: 0 in 0..=51,
    ring_slack: 1 in 0..=5,
    ring_penalty: 75 in 20..=160,
    traffic_weight: 12 in 0..=36,
}

impl Genome {
    /// Control followed by four different hypotheses for the first league.
    pub fn founders() -> [Self; 5] {
        let base = Self::default();
        [
            base,
            Self {
                pursuers: 3,
                chase_range: 21,
                mark_turns: 7,
                lead_steps: 3,
                ..base
            },
            Self {
                min_damage: 30,
                evade_hp: 70,
                risk_percent: 200,
                ..base
            },
            Self {
                chase_hp: 70,
                stand_off: 2,
                traffic_weight: 24,
                floor_turns: 24,
                ..base
            },
            Self {
                pursuers: 1,
                lead_steps: 0,
                ring_slack: 2,
                ring_penalty: 45,
                risk_percent: 0,
                ..base
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn rejects_missing_extra_and_out_of_bounds_genes() {
        for (key, bad) in [
            ("pursuers", 0),
            ("lead_steps", 6),
            ("risk_percent", 401),
            ("typo", 1),
        ] {
            let mut v = to_value(Genome::default()).unwrap();
            v[key] = json!(bad);
            assert!(from_value::<Genome>(v).is_err());
        }
        assert!(from_value::<Genome>(json!({})).is_err());
    }

    #[test]
    fn seeded_crossover_and_mutation_are_bounded_and_repeatable() {
        let [base, a, b, _, _] = Genome::founders();
        let mut rng = Rng::new(73);
        let mut repeat = Rng::new(73);
        for k in 0..500 {
            let child = a.breed(b, &mut rng, k % 14);
            assert_eq!(child, a.breed(b, &mut repeat, k % 14));
            assert_eq!(child, from_value(to_value(child).unwrap()).unwrap());
        }
        let v = to_value(base.breed(base, &mut rng, 3)).unwrap();
        let original = to_value(base).unwrap();
        assert_eq!(
            v.as_object()
                .unwrap()
                .iter()
                .filter(|(k, x)| original[k] != **x)
                .count(),
            3
        );
    }
}
