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
}
