//! Search for fresh contacts only when the patrol has no nearby targets.
use crate::{
    api::{Arena, MouseDto, P2},
    model::Dir,
};

pub(crate) struct Sweep {
    start: P2,
    center: P2,
    radius: i32,
    tangent: [f64; 2],
    max_steps: u32,
}

/// The caller excludes assigned pursuers. A target within one ordinary
/// move plus a normal dash (including the target square) takes precedence.
pub(crate) fn sweep(a: &Arena, m: &MouseDto, center: P2, radius: i32) -> Option<Sweep> {
    if radius <= 0 || m.dash_cooldown > 1 || m.immunity_turns > 1 {
        return None;
    }
    let [x, y] = m.position;
    if a.enemy.iter().any(|e| {
        e.immunity_turns <= 1
            && x.abs_diff(e.position[0]) + y.abs_diff(e.position[1]) <= m.speed + 9
    }) {
        return None;
    }
    let (dx, dy) = (f64::from(x - center[0]), f64::from(y - center[1]));
    let len = dx.hypot(dy);
    if len == 0.0 {
        return None;
    }
    let (fx, fy) = Dir::parse(&m.facing)?.delta();
    // Continue along the current heading. For an exactly radial heading
    // break the tie with the same clockwise direction on all four sides.
    let sign = if dx * f64::from(fy) - dy * f64::from(fx) < 0.0 {
        -1.0
    } else {
        1.0
    };
    Some(Sweep {
        start: m.position,
        center,
        radius,
        tangent: [-dy * sign / len, dx * sign / len],
        max_steps: m.speed.min(8),
    })
}

impl Sweep {
    /// Flip only when all visible medium-range contacts are behind the patrol.
    pub(crate) fn towards_contacts(mut self, a: &Arena, m: &MouseDto) -> Self {
        let mut behind = false;
        for e in &a.enemy {
            let dx = e.position[0] - self.start[0];
            let dy = e.position[1] - self.start[1];
            if e.immunity_turns > 1 || dx.unsigned_abs() + dy.unsigned_abs() > m.speed + 24 {
                continue;
            }
            if f64::from(dx) * self.tangent[0] + f64::from(dy) * self.tangent[1] >= 0.0 {
                return self;
            }
            behind = true;
        }
        if behind {
            self.tangent = self.tangent.map(|v| -v);
        }
        self
    }

    /// Keep a local contact's priority. In empty sectors, follow the nearest
    /// ally with a contact without pulling the patrol off the ring.
    pub(crate) fn towards_scout(mut self, a: &Arena, m: &MouseDto) -> Self {
        let dist = |p: P2, q: P2| p[0].abs_diff(q[0]) + p[1].abs_diff(q[1]);
        let contact = |p: P2, range: u32| {
            a.enemy
                .iter()
                .any(|e| e.immunity_turns <= 1 && dist(p, e.position) <= range)
        };
        if a.enemy.is_empty() || contact(self.start, 32) {
            return self;
        }
        let scout = a
            .mice
            .iter()
            .filter(|ally| ally.id != m.id)
            .map(|ally| (dist(self.start, ally.position), ally.position))
            .filter(|&(d, p)| d <= 48 && contact(p, 17))
            .min();
        if let Some((_, p)) = scout {
            let dx = f64::from(p[0] - self.start[0]);
            let dy = f64::from(p[1] - self.start[1]);
            if dx * self.tangent[0] + dy * self.tangent[1] < 0.0 {
                self.tangent = self.tangent.map(|v| -v);
            }
        }
        self
    }

    pub(crate) fn bonus(&self, q: P2) -> u32 {
        let dx = f64::from(q[0] - self.center[0]);
        let dy = f64::from(q[1] - self.center[1]);
        if (dx.hypot(dy) - f64::from(self.radius)).abs() > 2.0 {
            return 0;
        }
        let progress = f64::from(q[0] - self.start[0]) * self.tangent[0]
            + f64::from(q[1] - self.start[1]) * self.tangent[1];
        (45.0 * progress.clamp(0.0, f64::from(self.max_steps))).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patrol() -> MouseDto {
        MouseDto {
            position: [411, 18],
            speed: 8,
            facing: "right".into(),
            ..Default::default()
        }
    }

    #[test]
    fn bonus_is_directional_and_limited_to_ring() {
        let a = Arena::default();
        let mut m = patrol();
        let plan = sweep(&a, &m, [411; 2], 393).unwrap();
        assert_eq!(plan.bonus([419, 18]), 360);
        assert_eq!(plan.bonus([415, 18]), 180);
        assert_eq!(plan.bonus([403, 18]), 0);
        assert_eq!(plan.bonus([415, 21]), 0);
        m.facing = "left".into();
        let reverse = sweep(&a, &m, [411; 2], 393).unwrap();
        assert_eq!(reverse.bonus([403, 18]), 360);
        assert_eq!(reverse.bonus([419, 18]), 0);
    }

    #[test]
    fn contact_gate_respects_speed_and_expiring_immunity() {
        let mut m = patrol();
        let mut a = Arena {
            enemy: vec![MouseDto {
                position: [428, 18],
                immunity_turns: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(sweep(&a, &m, [411; 2], 393).is_none());
        a.enemy[0].position[0] += 1;
        assert!(sweep(&a, &m, [411; 2], 393).is_some());
        m.speed = 10;
        assert!(sweep(&a, &m, [411; 2], 393).is_none());
        a.enemy[0].immunity_turns = 2;
        assert!(sweep(&a, &m, [411; 2], 393).is_some());
        m.dash_cooldown = 2;
        assert!(sweep(&a, &m, [411; 2], 393).is_none());
        m.dash_cooldown = 1;
        m.immunity_turns = 2;
        assert!(sweep(&a, &m, [411; 2], 393).is_none());
    }

    fn at(id: &str, x: i32) -> MouseDto {
        MouseDto {
            id: id.into(),
            position: [x, 18],
            ..Default::default()
        }
    }

    fn follows_left(a: &Arena) -> bool {
        let m = patrol();
        sweep(a, &m, [411; 2], 393)
            .unwrap()
            .towards_scout(a, &m)
            .bonus([403, 18])
            == 360
    }

    #[test]
    fn scout_ranges_are_inclusive_and_ignore_protected_targets() {
        let mut a = Arena {
            mice: vec![at("scout", 363)],
            enemy: vec![at("far", 346)],
            ..Default::default()
        };
        a.enemy[0].immunity_turns = 1;
        assert!(follows_left(&a)); // scout at 48, contact at 17
        a.mice[0].position[0] = 362;
        assert!(!follows_left(&a)); // scout at 49
        a.mice[0].position[0] = 363;
        a.enemy[0].position[0] = 345;
        assert!(!follows_left(&a)); // contact at 18
        a.enemy[0].position[0] = 346;
        a.enemy[0].immunity_turns = 2;
        assert!(!follows_left(&a));
        a.enemy[0].immunity_turns = 0;
        a.enemy.push(at("local", 444));
        assert!(follows_left(&a)); // 33
        a.enemy[1].position[0] = 443;
        a.enemy[1].immunity_turns = 1;
        assert!(!follows_left(&a)); // 32
        a.enemy[1].immunity_turns = 2;
        assert!(follows_left(&a));
        a.enemy.clear();
        assert!(!follows_left(&a));
    }

    #[test]
    fn nearest_scout_wins_with_position_breaking_ties() {
        let mut a = Arena {
            mice: vec![at("left", 371), at("right", 450)],
            enemy: vec![at("west", 362), at("east", 460)],
            ..Default::default()
        };
        assert!(!follows_left(&a)); // right scout closer
        a.mice[1].position[0] = 451;
        assert!(follows_left(&a));
        a.mice.reverse();
        assert!(follows_left(&a));
    }
}
