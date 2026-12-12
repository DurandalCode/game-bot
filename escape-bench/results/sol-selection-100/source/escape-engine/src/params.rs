//! Rule constants. Defaults come from the published rules (Dec 11 2026);
//! anything marked ASSUMPTION is not stated in the rules and can be refitted
//! from live logs.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    // round
    pub turns: u32,
    pub turn_ms: u64,
    pub squad_size: usize,
    pub max_hp: i32,

    // movement
    pub speed: usize,
    pub boots_bonus: usize,

    // dash
    pub dash_range: usize,
    pub dash_boosted_range: usize,
    pub dash_boost_cost: u32,
    pub dash_cooldown: u32,
    pub dmg_front: i32,
    pub dmg_side: i32,
    pub dmg_back: i32,

    // carrying and healing
    pub carry_coins: u32,
    pub carry_cheese: u32,
    pub belt_bonus: u32,
    pub heal_hp: i32,

    // traps
    pub hatch_pct: i32,
    pub ball_pct: i32,
    pub ball_speed: usize,
    /// trap fired on turn N is active again at N + trap_rearm
    pub trap_rearm: u32,
    pub teleport_radius: i32,
    /// traps are not placed within this many BFS steps of a spawn
    pub trap_safe_steps: u32,

    // spawn
    pub spawn_grace: u32,
    pub spawn_dmg_pct: i32,
    pub immunity_turns: u32,
    pub recall_threshold: usize,
    pub respawn_wait: u32,

    // scoring
    pub score_per_mouse: i64,
    pub score_per_coin: i64,
    /// penalty = ceil(S * rate * L), computed exactly. Configs keep the old key
    /// and form: `"penalty_rate": 0.005`; also accepted: `"0.005"`, `"1/200"`, `[1, 200]`.
    pub penalty_rate: Rate,

    // HYPOTHESIS (not in the rules text, which states N+6 for stationary traps):
    // a ball that hit a mouse is disarmed until N + ball_rearm, and hits at most
    // one mouse per turn. The API's `active: false` confirms a disarmed state,
    // not its length. Check against a server record before relying on it.
    pub ball_rearm: u32,
    pub ball_single_hit: bool,

    // map generation (ASSUMPTION: real sizes unknown, coordinates in logs reach ~800)
    pub map_radius: i32,
    pub spawn_zones: usize,
    pub coin_piles: usize,
    pub cheese_piles: usize,
    pub items_each: usize,
    pub hatches: usize,
    pub teleports: usize,
    pub balls: usize,
    /// ASSUMPTION: share of maze walls removed to create loops
    pub braid: f64,
    /// ASSUMPTION: a picked pile reappears after this many turns (0 = never)
    pub resource_respawn: u32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            turns: 900,
            turn_ms: 1500,
            squad_size: 10,
            max_hp: 100,
            speed: 5,
            boots_bonus: 2,
            dash_range: 8,
            dash_boosted_range: 11,
            dash_boost_cost: 1,
            dash_cooldown: 4,
            dmg_front: 20,
            dmg_side: 30,
            dmg_back: 50,
            carry_coins: 5,
            carry_cheese: 2,
            belt_bonus: 2,
            heal_hp: 50,
            hatch_pct: 50,
            ball_pct: 75,
            ball_speed: 4,
            trap_rearm: 6,
            teleport_radius: 10,
            trap_safe_steps: 19,
            spawn_grace: 10,
            spawn_dmg_pct: 10,
            immunity_turns: 5,
            recall_threshold: 3,
            respawn_wait: 5,
            score_per_mouse: 1,
            score_per_coin: 15,
            penalty_rate: Rate { num: 5, den: 1000 },
            map_radius: 60,
            spawn_zones: 12,
            coin_piles: 220,
            cheese_piles: 90,
            items_each: 25,
            hatches: 60,
            teleports: 40,
            balls: 20,
            ball_rearm: 6,
            ball_single_hit: true,
            braid: 0.12,
            resource_respawn: 60,
        }
    }
}

impl Params {
    pub fn load(path: Option<&str>) -> std::io::Result<Params> {
        match path {
            None => Ok(Params::default()),
            Some(p) => {
                let s = std::fs::read_to_string(p)?;
                serde_json::from_str(&s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            }
        }
    }
}

/// An exact non-negative rational, read from a decimal without going through
/// binary floating point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub num: i64,
    pub den: i64,
}

impl Rate {
    /// ceil(value * self * count) with a wide intermediate; 0 for value <= 0.
    pub fn ceil_mul(self, value: i64, count: u32) -> i64 {
        let n = value as i128 * self.num as i128 * count as i128;
        if n <= 0 {
            return 0;
        }
        let d = self.den as i128;
        ((n + d - 1) / d) as i64
    }

    pub fn parse(s: &str) -> Result<Rate, String> {
        let s = s.trim();
        if let Some((a, b)) = s.split_once('/') {
            let num: i64 = a.trim().parse().map_err(|_| format!("bad rate {s}"))?;
            let den: i64 = b.trim().parse().map_err(|_| format!("bad rate {s}"))?;
            return Rate::new(num, den);
        }
        // decimal with optional exponent: 0.005, 5e-3, 5E-3
        let (mant, exp) = match s.find(['e', 'E']) {
            Some(i) => (&s[..i], s[i + 1..].parse::<i32>().map_err(|_| format!("bad rate {s}"))?),
            None => (s, 0),
        };
        let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
        if int.starts_with('-') {
            return Err(format!("negative rate {s}"));
        }
        let digits = format!("{int}{frac}");
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("bad rate {s}"));
        }
        let mut num: i128 = digits.parse().map_err(|_| format!("bad rate {s}"))?;
        let mut den: i128 = 1;
        let scale = frac.len() as i32 - exp;
        if scale >= 0 {
            den = 10i128.checked_pow(scale as u32).ok_or("rate too precise")?;
        } else {
            num = num.checked_mul(10i128.checked_pow((-scale) as u32).ok_or("rate too large")?).ok_or("rate too large")?;
        }
        let g = gcd(num, den);
        let (num, den) = (num / g.max(1), den / g.max(1));
        Rate::new(i64::try_from(num).map_err(|_| "rate too large")?, i64::try_from(den).map_err(|_| "rate too precise")?)
    }

    fn new(num: i64, den: i64) -> Result<Rate, String> {
        if den <= 0 || num < 0 {
            return Err(format!("rate must be a non-negative fraction, got {num}/{den}"));
        }
        Ok(Rate { num, den })
    }
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

impl Serialize for Rate {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // the old config form: a plain number
        s.serialize_f64(self.num as f64 / self.den as f64)
    }
}

impl<'de> Deserialize<'de> for Rate {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Rate, D::Error> {
        use serde::de::Error;
        let v = serde_json::Value::deserialize(d)?;
        match &v {
            // Number's text is the shortest round-trip decimal ("0.005"), read exactly
            serde_json::Value::Number(n) => Rate::parse(&n.to_string()).map_err(D::Error::custom),
            serde_json::Value::String(s) => Rate::parse(s).map_err(D::Error::custom),
            serde_json::Value::Array(a) if a.len() == 2 => {
                let num = a[0].as_i64().ok_or_else(|| D::Error::custom("rate numerator"))?;
                let den = a[1].as_i64().ok_or_else(|| D::Error::custom("rate denominator"))?;
                Rate::new(num, den).map_err(D::Error::custom)
            }
            _ => Err(D::Error::custom("penalty_rate: number, \"a/b\" or [a, b]")),
        }
    }
}
