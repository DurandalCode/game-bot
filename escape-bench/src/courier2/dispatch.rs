//! Speed-8 courier policies. Only observed loot and traversed cells are
//! used to value bags. Contents are hidden until pickup.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    Freight25,
    First,
    Rich,
    Cache,
    Stock,
    Lane,
    March,
    Drive,
    Express,
    Clinic,
    Basket,
    Column,
    Sustain,
    Prospect,
    Topup,
    Scout,
    Shield,
    Harvest,
    Beacon,
    Rescue,
    Cove,
    Haven,
}

impl Dispatch {
    pub(super) fn topup(self) -> bool {
        matches!(
            self,
            Self::Topup | Self::Scout | Self::Shield | Self::Harvest | Self::Beacon | Self::Rescue
        )
    }

    pub(super) fn rich(self) -> bool {
        matches!(self, Self::Rich | Self::Cache | Self::Express)
    }
}

impl Courier2 {
    pub(super) fn select_runner(&mut self, a: &Arena) {
        self.runner = None;
        if self.dispatch != Some(Dispatch::First) || self.paid {
            return;
        }
        // Re-evaluate each turn. No assignment survives a death or a teleport.
        self.runner = a
            .mice
            .iter()
            .filter(|m| m.pocket.coins >= 4)
            .min_by_key(|m| {
                (
                    self.radius(m.position),
                    std::cmp::Reverse(m.pocket.coins),
                    &m.id,
                )
            })
            .map(|m| m.id.clone());
    }

    pub(super) fn dispatch_value(&self, m: &MouseDto, i: usize, base: i32) -> i32 {
        let Some(policy) = self.dispatch else {
            return base;
        };
        let c = self.cells[i];
        if self.runner.as_ref() == Some(&m.id) {
            // Keep emergency healing and protection, skip optional shopping.
            return if c.loot & (CHEESE | CAP) != 0 {
                base
            } else {
                0
            };
        }
        let load = m.pocket.coins;
        let capacity = 7 + 2 * u32::from(m.equipment.belt > 0);
        if policy.basket() {
            return self.inner_pickup(m, i, base);
        }
        if policy == Dispatch::Stock {
            if c.loot & CAP != 0 && m.equipment.cap == 0 {
                return base.max(295);
            }
            if c.loot & CHEESE != 0 && m.pocket.cheese < 2 {
                return base.max(match (m.hp, m.pocket.cheese) {
                    (0..=75, _) => 390,
                    (_, 0) => 215,
                    _ => 95,
                });
            }
        }
        if !policy.rich() || load >= capacity || (load != 0 && m.hp <= 50) {
            return base;
        }
        if c.loot & COIN != 0 {
            return base.max(match load {
                0 => 320,
                1..=4 => 230,
                _ => 110,
            });
        }
        if matches!(policy, Dispatch::Cache | Dispatch::Express) && c.loot & BAG != 0 && !c.crossed
        {
            // Rim bags often contain no cargo. Prefer bags near the exit.
            let r = self.radius(self.pos(i));
            if r < self.center()[0] * 3 / 4 {
                return base.max(if load == 0 { 180 } else { 95 });
            }
        }
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_does_not_retry_crossed_bags_and_stock_respects_capacity() {
        let mut bot = Courier2 {
            dispatch: Some(Dispatch::Cache),
            ..Default::default()
        };
        bot.init(&Arena::default(), [51; 2]);
        let i = bot.idx([22, 23]);
        let mut m = MouseDto {
            hp: 100,
            ..Default::default()
        };
        bot.cells[i].loot = BAG;
        assert_eq!(bot.dispatch_value(&m, i, 36), 180);
        bot.cells[i].crossed = true;
        assert_eq!(bot.dispatch_value(&m, i, 36), 36);
        bot.cells[i].loot = COIN;
        m.pocket.coins = 7;
        assert_eq!(bot.dispatch_value(&m, i, 0), 0);
        bot.dispatch = Some(Dispatch::Stock);
        bot.cells[i].loot = CHEESE;
        m.hp = 50;
        assert_eq!(bot.dispatch_value(&m, i, 190), 390);
        m.pocket.cheese = 2;
        assert_eq!(bot.dispatch_value(&m, i, 0), 0);
    }
}
