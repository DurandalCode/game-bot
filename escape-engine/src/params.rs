//! Rule constants and the two emulator profiles.
//!
//! `Params::default()` is the **local-123** profile: the rules text, a 123×123
//! map, squads of 10, and the engine semantics of the `sol-selection-100`
//! experiment (escape-bench/results/sol-selection-100). Keep it unchanged so
//! that experiment replays. `Params::test_server()` is the **test-server**
//! profile, fitted to the recorded games on games-test.datsteam.dev
//! (2026-12-11); see escape-bench/results/server-calibration/report.md for how
//! each value was measured. Anything marked ASSUMPTION is not measured.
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
    /// Cells per turn. local-123: 4, as the rules text says. test-server: 6,
    /// CONFIRMED (2026-12-11, 7 sightings of the same ball on consecutive
    /// turns), disarmed or not.
    pub ball_speed: usize,
    /// trap fired on turn N is active again at N + trap_rearm
    pub trap_rearm: u32,
    pub teleport_radius: i32,
    /// traps are not placed within this many BFS steps of a spawn
    pub trap_safe_steps: u32,

    // spawn
    pub spawn_grace: u32,
    pub spawn_dmg_pct: i32,
    /// Immunity duration after leaving the start zone, by balance revision.
    /// See `immunity_exit_turn_counts` for how the server shows them.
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
    /// HYPOTHESIS (one hit seen on the test server): a ball that hits a mouse
    /// stops on the collision cell; the next /api/arena showed it there,
    /// disarmed, with its direction unchanged.
    pub ball_stops_on_hit: bool,

    // Test-server semantics. Each is false in local-123 (the engine of the
    // sol-selection-100 experiment) and true in test-server.
    /// ASSUMPTION in form, fitted to the test server: the first /api/arena
    /// after the exit turn shows `immunityTurns` 4, then 3, 2, 1, 0 (own squads
    /// and enemies, 2026-12-11), so the exit turn counts as the first of the
    /// 5. Whether a hit on the turn the counter shows 0 still misses was not
    /// observed. false: the counter starts at `immunity_turns`.
    pub immunity_exit_turn_counts: bool,
    /// CONFIRMED: a ball collision is resolved along the ball's own path (the
    /// first mouse it meets is hit), the trapEvent names the collision cell,
    /// and a mouse killed by a ball gets reason "trap". false: mice are tested
    /// in index order, the event names the mouse's end cell, reason "dead".
    pub ball_server_resolution: bool,
    /// CONFIRMED: a teleport leaves no trapEvent (only reason "teleport").
    pub teleport_silent: bool,
    /// CONFIRMED: coins and cheese come as `[x, y]` without an amount, and a
    /// visible enemy carries `walked` (its last turn's cells). false: piles
    /// are `[x, y, n]` and there is no `walked`.
    pub server_wire: bool,
    /// MEASURED (test-server-v2): vision keeps only cells whose
    /// centre-to-centre line from the mouse is clear (`vision::Rule::SERVER_V2`).
    /// Over 23 rounds of frames it cuts cells shown wrongly from 40 % to 4 %
    /// (escape-bench/results/server-v2/report.md, section 3). false: plain shadowcasting.
    #[serde(default)]
    pub vision_centre_line: bool,
    /// MEASURED (test-server-v2): on the rim band (r >= 0.935 of the half
    /// side, where the start rooms are) a coin, cheese or item pile drawn by
    /// the generator is kept with this chance, [coins, cheese, items]. What our
    /// mice saw there over 23 rounds is 4x fewer coins and 3x less cheese per
    /// cell than a uniform layout gives (escape-bench/results/server-v2/report.md, section 4). 1.0 keeps
    /// the uniform layout and the original random draws.
    #[serde(default = "ones3")]
    pub rim_resource_keep: [f64; 3],
    /// MEASURED (test-server-v2): balls start at least 8 cells inside the rim
    /// band; the server showed 0.5 ball sightings per 10k rim cells against
    /// 92 in the band inside it.
    #[serde(default)]
    pub rim_ball_free: bool,
    /// SCENARIO (centre unexplored, see escape-bench/results/server-v2/report.md, section 6): hatches,
    /// teleports and balls are multiplied by this. 1.0 keeps the original
    /// counts and draws.
    #[serde(default = "one")]
    pub trap_scale: f64,
    /// SCENARIO: the exit is every floor cell within this Chebyshev distance
    /// of the centre (0: the single centre cell, the original layout).
    #[serde(default)]
    pub exit_radius: i32,

    // Map generation. local-123 builds a 1-cell maze of radius `map_radius`.
    // test-server builds the same maze on a coarse grid and scales it by
    // `maze_scale`, so corridors and walls are 2 cells thick, and lines the rim
    // with small start rooms (CONFIRMED geometry, see the calibration report).
    /// Side of the square map; 0 = `2 * map_radius + 3` (local-123).
    pub map_size: i32,
    /// 1 = local-123 maze; 2 = every maze cell becomes a 2×2 block.
    pub maze_scale: i32,
    /// Rim layout of test-server: start rooms `spawn_room` cells across and
    /// `spawn_depth` deep with one door toward the centre, side by side every
    /// `spawn_room + 1` cells along the circle at radius `spawn_ring`.
    /// false = local-123's `spawn_zones` 4×4 blocks with long corridors.
    pub spawn_rooms: bool,
    pub spawn_room: i32,
    /// Depth of a start room toward the centre (test-server: 3). The 1-wide
    /// corridor from the room to the ring is part of the zone too, so a fresh
    /// squad spans 3×5 most often, as observed.
    pub spawn_depth: i32,
    /// Radius of the room centres (test-server: 399 on the 823 map: rooms at
    /// 398–400, their corridors end at 396 where foreign doors were refused,
    /// and fresh squads average 398–399, as observed).
    pub spawn_ring: i32,
    /// Outer ring corridor: centre radius and half width, in full cells
    /// (test-server: 392 ± 2). 0 = local-123's `map_radius - 9`, 1 cell wide.
    pub outer_ring: i32,
    pub ring_half_width: f64,
    /// When true, `coin_piles`, `cheese_piles`, `items_each`, `hatches`,
    /// `teleports` and `balls` are counts per 10 000 floor cells instead of
    /// counts per map.
    pub per_10k_floor: bool,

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
            ball_stops_on_hit: false,
            immunity_exit_turn_counts: false,
            ball_server_resolution: false,
            teleport_silent: false,
            server_wire: false,
            vision_centre_line: false,
            rim_resource_keep: [1.0; 3],
            rim_ball_free: false,
            trap_scale: 1.0,
            exit_radius: 0,
            map_size: 0,
            maze_scale: 1,
            spawn_rooms: false,
            spawn_room: 3,
            spawn_depth: 5,
            spawn_ring: 0,
            outer_ring: 0,
            ring_half_width: 0.75,
            per_10k_floor: false,
            braid: 0.12,
            resource_respawn: 60,
        }
    }
}

/// Names accepted by `Params::profile` and the CLIs.
pub const CURRENT_BALANCE: &str = "test-server-7x8";
/// The speed-8 balance of training rounds 49+ (2026-12-12). Not the
/// default: CURRENT_BALANCE stays `test-server-7x8` so tools that read it keep
/// their behaviour until their owners switch.
pub const SPEED8_BALANCE: &str = "test-server-7x8-speed8";
pub const PROFILES: [&str; 8] = [
    "local-123",
    "test-server",
    "test-server-911",
    "test-server-v2",
    "test-server-v2-optimistic",
    "test-server-v2-pessimistic",
    CURRENT_BALANCE,
    SPEED8_BALANCE,
];

impl Params {
    /// local-123 under its explicit name (same as `Default`).
    pub fn local_123() -> Params {
        Params::default()
    }

    /// The test-server profile: the 823×823 map seen from round 18516 on.
    /// Measured values are marked in escape-bench/results/server-calibration.
    pub fn test_server() -> Params {
        Params {
            // CONFIRMED: every expedition had 5 mice (148 of 148 in the
            // calibration rounds), never more than 5 of one enemy team in view.
            squad_size: 5,
            // CONFIRMED (2026-12-11/12): the server refused 34 recalls with
            // "recall needs fewer than 3 active mice, the squad has 3" and
            // accepted 129 with 1 or 2 mice. RULES.txt says 3 or fewer.
            recall_threshold: 2,
            // CONFIRMED rules values kept from local-123: turns 900, spawn
            // grace 10 and 10 % per turn (all waiting mice died on the 20th
            // turn), respawn after 5 empty turns, 5 steps a move.
            ball_speed: 6,
            ball_stops_on_hit: true,
            immunity_exit_turn_counts: true,
            ball_server_resolution: true,
            teleport_silent: true,
            server_wire: true,
            // CONFIRMED: `size` [823, 823]; walls reach 6..816, so the outer
            // wall is at radius ~405 around (411, 411).
            map_size: 823,
            map_radius: 405,
            // CONFIRMED: inside the rim, floor sits in 2×2 blocks on a lattice
            // of step 4 around the centre, runs of floor are 2, 6, 10, 14…
            maze_scale: 2,
            // CONFIRMED: 3×3 start rooms with 1-cell walls between them and a
            // 1-wide corridor to the ring that is part of the zone; the ends of
            // foreign corridors (reason "spawn") all lie at radius 396; own
            // squads start at 398–403.
            spawn_rooms: true,
            spawn_room: 3,
            spawn_depth: 3,
            spawn_ring: 399,
            // CONFIRMED: a 4–5 cell wide ring corridor at radius 391–395
            // (so the zone corridors end at 396, as observed).
            outer_ring: 393,
            ring_half_width: 2.0,
            per_10k_floor: true,
            // CONFIRMED for teleports: the same teleport fired again 5 turns
            // later twice (18512 turn 382→387, 18513 turn 464→469; gaps seen:
            // 5, 5, 6, 7), and walks over a fired teleport 1–4 turns later never
            // teleported. RULES.txt says N + 6. ASSUMPTION: hatches the same
            // (the closest repeat seen was 7 turns).
            trap_rearm: 5,
            // Per 10 000 floor cells. Traps: the local-123 densities, which
            // the server matched (balls 0.36 % of visible inner floor, static
            // traps 2.3 % of walked inner cells). Coins and cheese: measured
            // on the inner band r < 385 (13 and 23 per 10 000 seen floor
            // cells); the rim is emptier. Items: none was ever seen lying on
            // the test server, ASSUMPTION 2 per 10 000.
            coin_piles: 13,
            cheese_piles: 23,
            items_each: 2,
            // local-123: 60, 40 and 20 on ~5 825 floor cells
            hatches: 103,
            teleports: 69,
            balls: 34,
            ..Params::default()
        }
    }

    /// The 911×911 map of rounds 18511–18515 (same layout, larger).
    pub fn test_server_911() -> Params {
        Params { map_size: 911, map_radius: 449, spawn_ring: 443, outer_ring: 437, ..Params::test_server() }
    }

    /// test-server-v2: the engine of the test server after the audit of
    /// 2026-12-12 (escape-bench/results/server-v2/report.md). On top of
    /// `test_server` (whose recall fixes are CONFIRMED and apply there too):
    /// the measured vision rule, thinner resources and no balls on the rim,
    /// carry capacity 7. The rival population of ~250 teams lives in the
    /// bench (`rivals`, `arena`).
    pub fn test_server_v2() -> Params {
        Params {
            vision_centre_line: true,
            rim_resource_keep: [0.26, 0.34, 0.34],
            rim_ball_free: true,
            // MEASURED on the scoreboard, rounds 1-40: 168 teams evacuated,
            // coins per evacuated mouse never above 7 and exactly 7 for 109
            // of them; points = 15 per coin. Belts are on 1 % of the mice we
            // see, so 7 is the base capacity, not 5 + belt. What a belt adds
            // on the server is UNKNOWN (kept at +2).
            carry_coins: 7,
            ..Params::test_server()
        }
    }

    /// Balance announcement, 2026-12-12. Preserve historical calibration and
    /// replay profiles. The exit turn still counts unless new logs disprove it.
    pub fn test_server_7x8() -> Params {
        Params { squad_size: 7, immunity_turns: 8, ..Params::test_server_v2() }
    }

    /// Balance of training round 49 (18558, 2026-12-12) on:
    /// CONFIRMED `speed` 8 for every mouse without boots in rounds 49 and 50
    /// (rounds up to 48: 5), squads of up to 7, immunityTurns at most 7 after
    /// the exit (8 with the exit turn counted), 823×823 map. What boots, dash
    /// ranges and the rest became is in
    /// escape-bench/results/balance-speed8/report.md; values not measured
    /// there are kept from `test_server_7x8` (boots +2 is ASSUMED).
    pub fn test_server_7x8_speed8() -> Params {
        Params { speed: 8, ..Params::test_server_7x8() }
    }

    /// Centre scenarios around test-server-v2. Nobody of ours got deeper than
    /// radius 302 of 405, so the centre is ASSUMED: `optimistic` halves the
    /// hidden traps and balls and widens the exit to a 5×5 plaza,
    /// `pessimistic` doubles the traps. Base = `test_server_v2`.
    pub fn test_server_v2_centre(scenario: &str) -> Option<Params> {
        let base = Params::test_server_v2();
        match scenario {
            "optimistic" => Some(Params { trap_scale: 0.5, exit_radius: 2, ..base }),
            "base" => Some(base),
            "pessimistic" => Some(Params { trap_scale: 2.0, ..base }),
            _ => None,
        }
    }

    pub fn profile(name: &str) -> Option<Params> {
        match name {
            "test-server-v2-optimistic" => Params::test_server_v2_centre("optimistic"),
            "test-server-v2-pessimistic" => Params::test_server_v2_centre("pessimistic"),
            CURRENT_BALANCE => Some(Params::test_server_7x8()),
            SPEED8_BALANCE => Some(Params::test_server_7x8_speed8()),
            "test-server-v2" => Some(Params::test_server_v2()),
            "local-123" | "default" => Some(Params::local_123()),
            "test-server" => Some(Params::test_server()),
            "test-server-911" => Some(Params::test_server_911()),
            _ => None,
        }
    }

    /// `path` is a JSON file (missing keys take the local-123 values) or one
    /// of `PROFILES`.
    pub fn load(path: Option<&str>) -> std::io::Result<Params> {
        match path {
            None => Ok(Params::default()),
            Some(name) if Params::profile(name).is_some() => Ok(Params::profile(name).unwrap()),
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

fn ones3() -> [f64; 3] {
    [1.0; 3]
}

fn one() -> f64 {
    1.0
}
