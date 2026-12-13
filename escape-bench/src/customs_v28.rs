//! Factorial trial against 2.6. No delayed recalls or speculative dash bonuses.
use crate::customs_v2::CustomsV2;

impl CustomsV2 {
    pub(crate) fn trial28(name: &str) -> Option<Self> {
        let mask = name.strip_prefix("m28-")?.parse::<u8>().ok()?;
        if !(1..=7).contains(&mask) {
            return None;
        }
        Some(Self::from_mask28(mask))
    }

    /// Frozen before the two independent control sets 28301 and 28401.
    pub fn customs28() -> Self {
        Self::from_mask28(7)
    }

    fn from_mask28(mask: u8) -> Self {
        Self::customs26().mutate24(|w| {
            w.opts27.scout = mask & 1 != 0;
            w.opts27.fragile = mask & 2 != 0;
            w.opts27.rally = mask & 4 != 0;
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::lineup::Bot;

    #[test]
    fn only_factorial_masks_are_available() {
        for mask in 0..=8 {
            assert_eq!(Bot::by_name(&format!("m28-{mask}")).is_some(), (1..=7).contains(&mask));
        }
    }
}
