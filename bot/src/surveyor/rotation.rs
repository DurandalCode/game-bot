//! Alternate on distinct observed round IDs, independent of their spelling,
//! turn numbering, respawns and connection gaps. Keep only one live bot.
use escape_bench::lineup::Bot;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Default)]
pub(super) enum Schedule {
    #[default]
    Rotate25,
    Rotate26,
}

impl Schedule {
    fn mode(self) -> &'static str {
        match self {
            Self::Rotate25 => "rotate25",
            Self::Rotate26 => "rotate26",
        }
    }

    fn order(self) -> [&'static str; 2] {
        match self {
            Self::Rotate25 => ["tide-drive", "customs25"],
            Self::Rotate26 => ["customs26", "tide-drive26"],
        }
    }
}

#[derive(Default)]
pub(super) struct Rotation {
    schedule: Schedule,
    seen: HashSet<String>,
    current: Option<String>,
    index: usize,
    bot: Option<Bot>,
    pending: bool,
}

impl Rotation {
    pub(super) fn restore(events: &[Value], schedule: Schedule) -> Self {
        let mut state = Self {
            schedule,
            ..Self::default()
        };
        for row in events {
            if row["event"] != "round_policy" || row["mode"] != schedule.mode() {
                continue;
            }
            let Some(id) = row["round_id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(index) = schedule
                .order()
                .iter()
                .position(|name| row["policy"] == *name)
            else {
                continue;
            };
            if state.seen.insert(id.to_owned()) {
                state.current = Some(id.to_owned());
                state.index = index;
            }
        }
        state
    }

    pub(super) fn select(&mut self, id: &str) -> Option<&mut Bot> {
        if self.current.as_deref() != Some(id) {
            // A delayed frame from a completed round must not advance the cycle.
            if !self.seen.insert(id.to_owned()) {
                return None;
            }
            if self.current.is_some() {
                self.index = (self.index + 1) % self.schedule.order().len();
            }
            self.current = Some(id.to_owned());
            self.bot = None;
            self.pending = true;
        }
        Some(self.bot.get_or_insert_with(|| {
            Bot::by_name(self.schedule.order()[self.index]).expect("registered rotation policy")
        }))
    }

    pub(super) fn take_assignment(&mut self) -> Option<(&'static str, &'static str)> {
        std::mem::take(&mut self.pending)
            .then_some((self.schedule.mode(), self.schedule.order()[self.index]))
    }
}
