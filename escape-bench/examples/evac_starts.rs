//! Replay only spawn draws for the evac-cargo study, then measure the gate's
//! geometry on turn zero. Full-map distances are an offline diagnostic only.
use escape_bench::{engine::World, map::generate, model::Rng, params::Params};

fn main() {
    println!("seed,seat,initial_room,short_mice,median_l1,median_bfs");
    for (base, count) in [(86100, 8), (86200, 8), (86300, 8), (86400, 6)] {
        for seed in base + 1..=base + count {
            let p = Params::test_server_7x8();
            let center = p.map_size / 2;
            let grid = generate(&p, &mut Rng::new(seed)).grid;
            let distances = grid.bfs(&[grid.center]);
            let mut w = World::new(p, grid, seed ^ 0xA5A5, format!("m{seed}"));
            for t in 0..250 {
                w.add_team(&format!("t{t}"), &format!("t{t}"));
            }
            for seat in 0..12 {
                assert!(w.spawn(seat));
                let short = w
                    .mice
                    .iter()
                    .filter(|m| m.team == seat)
                    .filter(|m| {
                        let d = m.pos.0.abs_diff(center) + m.pos.1.abs_diff(center);
                        d as usize <= 96 * w.speed(m)
                    })
                    .count();
                let mut l1 = Vec::new();
                let mut bfs = Vec::new();
                for m in w.mice.iter().filter(|m| m.team == seat) {
                    l1.push(m.pos.0.abs_diff(center) + m.pos.1.abs_diff(center));
                    bfs.push(distances[w.grid.idx(m.pos).unwrap()]);
                }
                assert_eq!(l1.len(), 7);
                l1.sort_unstable();
                bfs.sort_unstable();
                assert_ne!(bfs[3], u32::MAX);
                println!(
                    "{seed},{seat},{},{short},{},{}",
                    w.team_zone[seat].unwrap(),
                    l1[3],
                    bfs[3]
                );
            }
        }
    }
}
