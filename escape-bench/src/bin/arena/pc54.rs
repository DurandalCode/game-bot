//! Sensitivity scenario from training round 54. This is not a server clone.
use escape_bench::{
    map::Grid,
    model::{Dir, Rng, Tile},
    params::Params,
};

pub(super) fn params() -> Params {
    Params {
        // At turn 73 three paths crossed one visible lane, each losing 75 HP.
        // No disarm and continuous motion are deliberately adverse hypotheses.
        ball_rearm: 0,
        ball_stops_on_hit: false,
        ball_single_hit: false,
        ..Params::test_server_7x8_speed8()
    }
}

// Probe the effect of partial 2x2 blocks. Sample only wall corners touching
// old floor, so we add no isolated islands and keep spawn geometry intact.
// The observation rate is subject to visibility bias, not a population fit.
pub(super) fn open_corners(grid: &mut Grid, seed: u64) {
    let mut rng = Rng::new(seed ^ 0x54a6);
    let mut open = Vec::new();
    let (cx, cy) = grid.center;
    for x in 0..grid.w {
        for y in 0..grid.h {
            let q = (x, y);
            if (x - cx).rem_euclid(4) < 2
                || (y - cy).rem_euclid(4) < 2
                || grid.tile(q) != Tile::Wall
                || grid.dist_c(q) >= 388.0
            {
                continue;
            }
            if Dir::ALL.iter().any(|d| grid.tile(d.step(q)) == Tile::Floor) && rng.below(100) < 16 {
                open.push(q);
            }
        }
    }
    for q in open {
        grid.set(q, Tile::Floor);
    }
}

#[test]
fn scenario_keeps_exit_rooms_and_spawn_ring() {
    use escape_bench::map::generate;
    let p = params();
    let mut g = generate(&p, &mut Rng::new(1)).grid;
    let old = g.clone();
    open_corners(&mut g, 1);
    let mut changes = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let q = (x, y);
            if old.tile(q) != g.tile(q) {
                changes += 1;
                assert_eq!((old.tile(q), g.tile(q)), (Tile::Wall, Tile::Floor));
                assert!(g.dist_c(q) < 388.0);
            }
        }
    }
    assert!(changes > 0);
}
