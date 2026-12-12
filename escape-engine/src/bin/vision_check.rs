//! Check the vision model against what the server showed.
//!
//!   vision_check JOURNAL.raw.jsonl [...]
//!
//! Each frame shows the union of what our mice see (`cells` + `walls`).
//! The map is rebuilt from everything seen in the whole round: known walls are
//! walls, known passages are floor, never-seen cells count as walls. A
//! never-seen cell cannot have been visible, so treating it as a wall is
//! consistent with the server. Mice standing in the frame (ours and
//! the enemies we see) occlude, as on the server. Per frame the engine's
//! visible set E (`vision::Vision::visible` for every own mouse) is compared
//! with the server's set S:
//!   missed = S \ E: the server showed it, the model does not;
//!   extra  = E \ S on known cells: the model sees it, the server did not.
//! Unseen enemies behind walls are not in the frame, so a few `extra` cells
//! can be occlusion by mice we did not see. That part is reported as
//! `extra_behind_unknown_mouse` when the cell right before it on the ray
//! from the mouse is a known passage the server did not show.
use escape_engine::{
    map::Grid,
    model::{Dir, Pos, Tile},
    shadow::read_journal,
    vision::{Rule, Vision},
};
use serde_json::json;
use std::collections::HashSet;

/// Brute-force line-of-sight rules to compare with the shadowcasting model.
#[derive(Clone, Copy, PartialEq)]
enum Los {
    Bresenham,
    /// every cell the centre-to-centre segment touches must be clear;
    /// at an exact corner crossing both diagonal cells must be clear
    SupercoverStrict,
    /// as strict, but a corner crossing is blocked only when both cells are
    SupercoverLenient,
    /// `n` rays over the full circle from the cell centre, marched in steps
    /// of 1/20 cell, each stopping at (and showing) the first blocker
    Rays(u32),
    /// a straight segment from `from` (shift of the start point from the cell
    /// centre along the facing, in cells) to the target centre, sampled finely;
    /// every cell it passes (other than the start and the target) must be clear
    March(f64),
}

fn blocks(g: &Grid, occ: &[u16], p: Pos) -> bool {
    match g.idx(p) {
        None => true,
        Some(i) => !g.tiles[i].walkable() || occ[i] > 0,
    }
}

fn line_clear(g: &Grid, occ: &[u16], a: Pos, b: Pos, los: Los) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    match los {
        Los::Bresenham => {
            let (sx, sy) = (dx.signum(), dy.signum());
            let (ax, ay) = (dx.abs(), dy.abs());
            let (mut x, mut y) = a;
            let mut err = ax - ay;
            loop {
                let e2 = 2 * err;
                if e2 > -ay {
                    err -= ay;
                    x += sx;
                }
                if e2 < ax {
                    err += ax;
                    y += sy;
                }
                if (x, y) == b {
                    return true;
                }
                if blocks(g, occ, (x, y)) {
                    return false;
                }
            }
        }
        Los::Rays(_) | Los::March(_) => unreachable!(),
        Los::SupercoverStrict | Los::SupercoverLenient => {
            // walk the segment in units of 1/(2|dx||dy|) along both axes
            let (nx, ny) = (dx.abs(), dy.abs());
            let (sx, sy) = (dx.signum(), dy.signum());
            let (mut ix, mut iy) = (0, 0);
            let (mut x, mut y) = a;
            while ix < nx || iy < ny {
                // compare (0.5 + ix) / nx with (0.5 + iy) / ny
                let lhs = (1 + 2 * ix) * ny;
                let rhs = (1 + 2 * iy) * nx;
                if lhs == rhs {
                    // exact corner
                    let c1 = blocks(g, occ, (x + sx, y));
                    let c2 = blocks(g, occ, (x, y + sy));
                    let blocked = if los == Los::SupercoverStrict { c1 || c2 } else { c1 && c2 };
                    x += sx;
                    y += sy;
                    ix += 1;
                    iy += 1;
                    if blocked && (x, y) != b {
                        return false;
                    }
                    if blocked && (x, y) == b {
                        return false;
                    }
                } else if lhs < rhs {
                    x += sx;
                    ix += 1;
                } else {
                    y += sy;
                    iy += 1;
                }
                if (x, y) == b {
                    return true;
                }
                if blocks(g, occ, (x, y)) {
                    return false;
                }
            }
            true
        }
    }
}

/// Every known cell in the forward half-plane within `reach` whose line from
/// `o` is clear; blockers are included when the line up to them is clear.
fn brute(g: &Grid, occ: &[u16], o: Pos, f: Dir, los: Los, reach: i32, known: &HashSet<Pos>, out: &mut Vec<Pos>) {
    let (fx, fy) = f.delta();
    out.push(o);
    if let Los::March(shift) = los {
        let (sx, sy) = (o.0 as f64 + 0.5 + shift * fx as f64, o.1 as f64 + 0.5 + shift * fy as f64);
        for y in (o.1 - reach)..=(o.1 + reach) {
            for x in (o.0 - reach)..=(o.0 + reach) {
                let p = (x, y);
                if p == o || (x - o.0) * fx + (y - o.1) * fy < 0 || !known.contains(&p) {
                    continue;
                }
                let (tx, ty) = (x as f64 + 0.5, y as f64 + 0.5);
                let n = (((tx - sx).abs() + (ty - sy).abs()) * 32.0).ceil() as i32;
                let mut clear = true;
                let mut last = o;
                for k in 1..n {
                    let t = k as f64 / n as f64;
                    let c = ((sx + (tx - sx) * t).floor() as i32, (sy + (ty - sy) * t).floor() as i32);
                    if c == last || c == p || c == o {
                        last = c;
                        continue;
                    }
                    last = c;
                    if blocks(g, occ, c) {
                        clear = false;
                        break;
                    }
                }
                if clear {
                    out.push(p);
                }
            }
        }
        return;
    }
    if let Los::Rays(n) = los {
        for k in 0..n {
            let ang = std::f64::consts::TAU * (k as f64 + 0.5 * std::env::var("VISION_RAY_OFFSET").map(|_| 1.0).unwrap_or(0.0)) / n as f64;
            let (dx, dy) = (ang.cos(), ang.sin());
            if dx * (fx as f64) + dy * (fy as f64) < -1e-9 {
                continue;
            }
            let (mut x, mut y) = (o.0 as f64 + 0.5, o.1 as f64 + 0.5);
            let mut last = o;
            for _ in 0..(reach as usize * 20) {
                x += dx * 0.05;
                y += dy * 0.05;
                let c = (x.floor() as i32, y.floor() as i32);
                if c == last {
                    continue;
                }
                last = c;
                if (c.0 - o.0) * fx + (c.1 - o.1) * fy < 0 {
                    break;
                }
                out.push(c);
                if blocks(g, occ, c) {
                    break;
                }
            }
        }
        out.sort();
        out.dedup();
        out.retain(|q| known.contains(q) || *q == o);
        return;
    }
    for y in (o.1 - reach)..=(o.1 + reach) {
        for x in (o.0 - reach)..=(o.0 + reach) {
            let p = (x, y);
            if p == o || (x - o.0) * fx + (y - o.1) * fy < 0 || !known.contains(&p) {
                continue;
            }
            if line_clear(g, occ, o, p, los) {
                out.push(p);
            }
        }
    }
}

fn main() {
    let los = match std::env::var("VISION_LOS").as_deref() {
        Ok("bresenham") => Some(Los::Bresenham),
        Ok("strict") => Some(Los::SupercoverStrict),
        Ok("lenient") => Some(Los::SupercoverLenient),
        Ok(r) if r.starts_with("rays") => Some(Los::Rays(r[4..].parse().unwrap())),
        Ok(r) if r.starts_with("march") => Some(Los::March(r[5..].parse().unwrap())),
        _ => None,
    };
    let reach: i32 = std::env::var("VISION_REACH").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    let rule = match std::env::var("VISION_RULE").as_deref() {
        Ok("centre") => Rule { centre_blockers: true, ..Rule::ORIGINAL },
        Ok("centre-noedge") => Rule { centre_blockers: true, edge_extension: false, ..Rule::ORIGINAL },
        Ok("noedge") => Rule { edge_extension: false, ..Rule::ORIGINAL },
        Ok("v2") => Rule::SERVER_V2,
        Ok("v2-nocorner") => Rule { corner_target: false, ..Rule::SERVER_V2 },
        Ok("v2-noedge") => Rule { edge_extension: false, ..Rule::SERVER_V2 },
        _ => Rule::ORIGINAL,
    };
    let mut all = json!({"rule": format!("{rule:?}")});
    let (mut ts, mut tm, mut te, mut tf, mut exact) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).expect("journal");
        let j = read_journal(&text);
        let mut walls: HashSet<Pos> = HashSet::new();
        let mut cells: HashSet<Pos> = HashSet::new();
        let (mut w, mut h) = (0, 0);
        for f in &j.frames {
            for c in &f.arena.walls {
                walls.insert((c[0], c[1]));
            }
            for c in &f.arena.cells {
                cells.insert((c[0], c[1]));
            }
            for c in f.arena.walls.iter().chain(&f.arena.cells) {
                w = w.max(c[0] + 2);
                h = h.max(c[1] + 2);
            }
        }
        let side = w.max(h);
        let known: HashSet<Pos> = cells.union(&walls).copied().collect();
        let mut tiles = vec![Tile::Wall; (side * side) as usize];
        for &(x, y) in &cells {
            if !walls.contains(&(x, y)) {
                tiles[(y * side + x) as usize] = Tile::Floor;
            }
        }
        let grid = Grid {
            w: side,
            h: side,
            tiles,
            center: (side / 2, side / 2),
            radius: side / 2,
            outer_ring: 0,
            mid_ring: 0,
            spawns: vec![],
        };
        let (mut n_s, mut n_missed, mut n_extra, mut frames, mut n_exact) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut single = (0u64, 0u64, 0u64); // frames with one own mouse: frames, missed, extra
        let mut examples = Vec::new();
        let mut occ = vec![0u16; (side * side) as usize];
        for f in &j.frames {
            let a = &f.arena;
            if a.mice.is_empty() || (a.cells.is_empty() && a.walls.is_empty()) {
                continue;
            }
            frames += 1;
            let mouse_mode = std::env::var("VISION_MICE").unwrap_or_default();
            let mut placed = Vec::new();
            for m in a.mice.iter().chain(&a.enemy).filter(|_| mouse_mode != "none" && mouse_mode != "column") {
                let i = (m.position[1] * side + m.position[0]) as usize;
                if i < occ.len() {
                    occ[i] += 1;
                    placed.push(i);
                }
            }
            let v = Vision { grid: &grid, mice: &occ };
            let mut e: HashSet<Pos> = HashSet::new();
            let mut buf = Vec::new();
            for m in &a.mice {
                let Some(dir) = Dir::parse(&m.facing) else { continue };
                buf.clear();
                let o = (m.position[0], m.position[1]);
                match los {
                    Some(l) => brute(&grid, &occ, o, dir, l, reach.min(60), &known, &mut buf),
                    None => v.visible_with(o, dir, rule, &mut buf),
                }
                if mouse_mode == "column" {
                    let (fx, fy) = dir.delta();
                    let fwd = |q: Pos| (q.0 - o.0) * fx + (q.1 - o.1) * fy;
                    let lat = |q: Pos| (q.0 - o.0) * fy - (q.1 - o.1) * fx;
                    let seen: HashSet<Pos> = buf.iter().copied().collect();
                    let blockers: Vec<Pos> = a.mice.iter().chain(&a.enemy).map(|m| (m.position[0], m.position[1])).filter(|q| *q != o && seen.contains(q)).collect();
                    buf.retain(|q| !blockers.iter().any(|b| lat(*b) == lat(*q) && fwd(*q) > fwd(*b) && (lat(*q) != 0 || fwd(*b) > 0)));
                }
                e.extend(buf.iter().copied().filter(|q| (q.0 - o.0).abs().max((q.1 - o.1).abs()) <= reach));
            }
            for i in placed {
                occ[i] -= 1;
            }
            let near = |q: &Pos| a.mice.iter().any(|m| (q.0 - m.position[0]).abs().max((q.1 - m.position[1]).abs()) <= reach);
            let s: HashSet<Pos> = a.cells.iter().chain(&a.walls).map(|c| (c[0], c[1])).filter(near).collect();
            let missed: Vec<Pos> = s.difference(&e).copied().collect();
            let extra: Vec<Pos> = e.difference(&s).copied().filter(|q| cells.contains(q) || walls.contains(q)).collect();
            if std::env::var("VISION_CLASSIFY").is_ok() && (a.mice.len() == 1 || std::env::var("VISION_SINGLE").is_err()) {
                if a.mice.len() == 1 && std::env::var("VISION_DUMP").is_ok() && (missed.len() + extra.len()) > 0 {
                    let o = (a.mice[0].position[0], a.mice[0].position[1]);
                    eprintln!("FRAME turn {} mouse {:?} {} enemies {:?}", a.turn_no, o, a.mice[0].facing, a.enemy.iter().map(|e| e.position).collect::<Vec<_>>());
                    let r: i32 = std::env::var("VISION_R").ok().and_then(|v| v.parse().ok()).unwrap_or(9);
                    for y in (o.1 - r)..=(o.1 + r) {
                        let mut row = String::new();
                        for x in (o.0 - r)..=(o.0 + r) {
                            let q = (x, y);
                            let wall = walls.contains(&q);
                            let known = wall || cells.contains(&q);
                            let ins = s.contains(&q);
                            let ine = e.contains(&q);
                            let ch = if q == o { '@' } else if a.enemy.iter().any(|m| (m.position[0], m.position[1]) == q) { 'E' }
                                else if !known { ' ' } else {
                                match (wall, ins, ine) {
                                    (true, true, true) => '#', (true, false, false) => '+', (true, true, false) => 'M', (true, false, true) => 'X',
                                    (false, true, true) => 'o', (false, false, false) => '.', (false, true, false) => 'm', (false, false, true) => 'x',
                                }
                            };
                            row.push(ch);
                        }
                        eprintln!("ROW {row}");
                    }
                }
                for q in &missed {
                    let o = a.mice.iter().map(|m| (m.position[0], m.position[1])).min_by_key(|o| (q.0 - o.0).abs() + (q.1 - o.1).abs()).unwrap();
                    let d = (q.0 - o.0).abs().max((q.1 - o.1).abs());
                    let kind = if walls.contains(q) { "wall" } else { "cell" };
                    let diag = (q.0 - o.0).abs() == (q.1 - o.1).abs();
                    let axis = q.0 == o.0 || q.1 == o.1;
                    eprintln!("missed {kind} d{} {}", d.min(12), if diag { "diag" } else if axis { "axis" } else { "other" });
                }
                for q in &extra {
                    let o = a.mice.iter().map(|m| (m.position[0], m.position[1])).min_by_key(|o| (q.0 - o.0).abs() + (q.1 - o.1).abs()).unwrap();
                    let d = (q.0 - o.0).abs().max((q.1 - o.1).abs());
                    let kind = if walls.contains(q) { "wall" } else { "cell" };
                    let diag = (q.0 - o.0).abs() == (q.1 - o.1).abs();
                    let axis = q.0 == o.0 || q.1 == o.1;
                    eprintln!("extra {kind} d{} {}", d.min(12), if diag { "diag" } else if axis { "axis" } else { "other" });
                }
            }
            n_s += s.len() as u64;
            n_missed += missed.len() as u64;
            n_extra += extra.len() as u64;
            n_exact += u64::from(missed.is_empty() && extra.is_empty());
            if a.mice.len() == 1 {
                single.0 += 1;
                single.1 += missed.len() as u64;
                single.2 += extra.len() as u64;
            }
            if (!missed.is_empty() || !extra.is_empty()) && examples.len() < 6 {
                let mut missed = missed.clone();
                let mut extra = extra.clone();
                missed.sort();
                extra.sort();
                missed.truncate(8);
                extra.truncate(8);
                examples.push(json!({
                    "turn": a.turn_no,
                    "mice": a.mice.iter().map(|m| json!([m.position, m.facing])).collect::<Vec<_>>(),
                    "enemies": a.enemy.len(),
                    "missed": missed, "extra": extra,
                }));
            }
        }
        let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().replace(".raw.jsonl", "");
        all[name] = json!({
            "frames": frames, "server_cells": n_s, "missed": n_missed, "extra": n_extra, "exact_frames": n_exact,
            "single_mouse": {"frames": single.0, "missed": single.1, "extra": single.2},
            "examples": examples,
        });
        ts += n_s;
        tm += n_missed;
        te += n_extra;
        tf += frames;
        exact += n_exact;
    }
    all["total"] = json!({
        "frames": tf, "server_cells": ts, "missed": tm, "extra": te, "exact_frames": exact,
        "missed_share": tm as f64 / ts.max(1) as f64, "extra_share": te as f64 / ts.max(1) as f64,
    });
    println!("{}", serde_json::to_string_pretty(&all).unwrap());
}
