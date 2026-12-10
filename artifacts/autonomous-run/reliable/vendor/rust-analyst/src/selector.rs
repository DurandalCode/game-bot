use crate::numeric::{Witness, MAXIMUMS, RULES};
use crate::strategy::SelectorSettings;
use serde_json::{json, Value};
use std::collections::VecDeque;

const MAX_HISTORY: usize = 32;
const MIN_SAMPLES: usize = 4;
const NAMES: [&str; 4] = ["advertised", "latest", "confirmed", "window_mode"];

#[derive(Default)]
struct History {
    recent: VecDeque<i64>,
}

impl History {
    fn record(&mut self, value: i64) {
        if self.recent.len() == MAX_HISTORY {
            self.recent.pop_front();
        }
        self.recent.push_back(value);
    }

    fn confirmed(&self, confirmations: usize) -> Option<i64> {
        let mut previous = None;
        let mut count = 0;
        for &value in self.recent.iter().rev() {
            count = if previous == Some(value) { count + 1 } else { 1 };
            if count == confirmations {
                return Some(value);
            }
            previous = Some(value);
        }
        None
    }

    fn mode(&self, window: usize) -> Option<i64> {
        let recent = self.recent.iter().rev().take(window);
        let mut winner = None;
        let mut most = 0;
        for &value in recent.clone() {
            let count = recent.clone().filter(|&&other| other == value).count();
            if count > most {
                winner = Some(value);
                most = count;
            }
        }
        winner
    }
}

#[derive(Default)]
pub struct Selector {
    histories: [History; RULES.len()],
    errors: [f64; NAMES.len()],
    active: usize,
    comparisons: usize,
    last_switch: usize,
    switches: usize,
}

impl Selector {
    fn predictions(&self, rule: usize, advertised: i64, config: &SelectorSettings) -> [i64; NAMES.len()] {
        let history = &self.histories[rule];
        [
            advertised,
            history.recent.back().copied().unwrap_or(advertised),
            history.confirmed(config.confirmations).unwrap_or(advertised),
            history.mode(config.window).unwrap_or(advertised),
        ]
    }

    pub fn record(&mut self, witness: Witness, advertised: i64, config: &SelectorSettings) -> Value {
        let before = self.active;
        let previous = self.histories[witness.rule].recent.back().copied();
        let predicted = self.predictions(witness.rule, advertised, config);
        for (error, prediction) in self.errors.iter_mut().zip(predicted) {
            let loss = (prediction - witness.value).abs() as f64 / MAXIMUMS[witness.rule] as f64;
            *error = (1.0 - config.decay) * *error + config.decay * loss;
        }
        self.comparisons += 1;
        self.histories[witness.rule].record(witness.value);
        if self.comparisons >= MIN_SAMPLES && self.comparisons - self.last_switch >= config.switch_cooldown {
            let best = (0..NAMES.len()).fold(self.active, |best, candidate| {
                if self.errors[candidate] < self.errors[best] { candidate } else { best }
            });
            if best != self.active && self.errors[self.active] - self.errors[best] >= config.switch_margin {
                self.active = best;
                self.last_switch = self.comparisons;
                self.switches += 1;
            }
        }
        let verdicts: serde_json::Map<_, _> = NAMES.iter().zip(predicted).map(|(&name, value)| {
            (name.into(), json!(value))
        }).collect();
        json!({
            "observed_tick": witness.tick, "rule": RULES[witness.rule], "observed": witness.value,
            "predictions": verdicts, "changed_measurement": previous.is_some_and(|value| value != witness.value),
            "switch": if before != self.active { Some([NAMES[before], NAMES[self.active]]) } else { None },
        })
    }

    pub fn estimates(&self, advertised: [i64; RULES.len()], config: &SelectorSettings) -> Vec<Value> {
        RULES.iter().zip(advertised).enumerate().filter_map(|(index, (&name, original))| {
            let value = self.predictions(index, original, config)[self.active];
            (value != original).then(|| json!({"rule": name, "value": value}))
        }).collect()
    }

    pub fn status(&self) -> Value {
        let scores: serde_json::Map<_, _> = NAMES.iter().zip(self.errors).map(|(&name, value)| {
            (name.into(), json!(value))
        }).collect();
        json!({"active": NAMES[self.active], "comparisons": self.comparisons,
               "switches": self.switches, "recent_errors": scores})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::DEFAULTS;

    #[test]
    fn predictions_are_scored_before_the_new_measurement_is_applied() {
        let mut selector = Selector::default();
        let config = SelectorSettings::from_json(&Value::Null);
        let outcome = selector.record(Witness { rule: 0, value: 4, tick: 20 }, 1, &config);
        assert_eq!(outcome["predictions"]["latest"], 1);
        assert_eq!(selector.record(Witness { rule: 0, value: 4, tick: 21 }, 1, &config)["predictions"]["latest"], 4);
    }

    #[test]
    fn switches_from_advertised_when_recent_predictions_improve() {
        let mut selector = Selector::default();
        let config = SelectorSettings::from_json(&Value::Null);
        for tick in 0..4 {
            selector.record(Witness { rule: 0, value: 1, tick }, 1, &config);
        }
        for tick in 4..9 {
            selector.record(Witness { rule: 0, value: 4, tick }, 1, &config);
        }
        assert_eq!(selector.status()["active"], "latest");
        assert_eq!(selector.estimates(DEFAULTS, &config)[0]["value"], 4);
        assert_eq!(selector.status()["switches"], 1);
    }

    #[test]
    fn stable_history_can_beat_the_most_recent_sample() {
        let mut selector = Selector::default();
        let config = SelectorSettings::from_json(&Value::Null);
        for (tick, value) in [5, 5, 5, 5, 1, 5, 5, 5, 1, 5, 5, 5].into_iter().enumerate() {
            selector.record(Witness { rule: 1, value, tick: tick as u64 }, 2, &config);
        }
        assert!(selector.errors[2] < selector.errors[1]);
        assert!(selector.errors[3] < selector.errors[1]);
        assert_ne!(selector.status()["active"], "latest");
    }
}
