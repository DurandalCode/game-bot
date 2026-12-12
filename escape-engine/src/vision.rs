//! Vision: a 180° half-plane in front of the head (side cells included),
//! unlimited range, walls and other mice occlude what is behind them.
//! Symmetric shadowcasting (exact rational slopes) over 4 quadrants, then the
//! half behind the head is dropped.
use crate::map::Grid;
use crate::model::*;

pub struct Vision<'a> {
    pub grid: &'a Grid,
    /// mouse occupancy, indexed like grid tiles
    pub mice: &'a [u16],
}

/// Variants of the line-of-sight rule (`Vision::visible_with`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// a blocker (wall, mouse) is shown only when its centre is in view, as
    /// free cells are; `false` shows every blocker any part of which is in
    /// view (the original rule)
    pub centre_blockers: bool,
    /// the "edge of a wall" extension (see `visible`)
    pub edge_extension: bool,
    /// keep only cells whose centre-to-centre segment from the mouse is
    /// clear (`line_clear`); fitted on the test-server frames, see
    /// escape-bench/results/server-v2/report.md (section 3)
    pub centre_line: bool,
    /// with `centre_line`: a diagonal step through a corner is blocked only
    /// when both cells beside the corner block; the target cell itself is
    /// shown even then
    pub corner_target: bool,
}

impl Rule {
    /// the rule of `visible` (local-123 and the original test-server profiles)
    pub const ORIGINAL: Rule = Rule { centre_blockers: false, edge_extension: true, centre_line: false, corner_target: false };
    /// the rule of the test-server-v2 profile
    pub const SERVER_V2: Rule = Rule { centre_blockers: false, edge_extension: true, centre_line: true, corner_target: true };
}

impl<'a> Vision<'a> {
    fn blocks(&self, p: Pos, origin: Pos) -> bool {
        if p == origin {
            return false;
        }
        match self.grid.idx(p) {
            None => true,
            Some(i) => !self.grid.tiles[i].walkable() || self.mice[i] > 0,
        }
    }

    /// Cells visible to a mouse at `origin` facing `facing`. Includes blockers
    /// (walls and the cells of occluding mice) and the origin itself.
    pub fn visible(&self, origin: Pos, facing: Dir, out: &mut Vec<Pos>) {
        self.visible_with(origin, facing, Rule::ORIGINAL, out)
    }

    /// `visible` under a chosen line-of-sight rule.
    pub fn visible_with(&self, origin: Pos, facing: Dir, rule: Rule, out: &mut Vec<Pos>) {
        let start = out.len();
        self.extend_view(origin, facing, rule, out);
        if rule.centre_line {
            let mut k = start;
            for i in start..out.len() {
                let p = out[i];
                if self.line_clear(origin, p, rule.corner_target) {
                    out[k] = p;
                    k += 1;
                }
            }
            out.truncate(k);
        }
    }

    /// Is the segment from the centre of `a` to the centre of `b` free of
    /// blockers (walls, mice) other than at its ends? Cells are walked in the
    /// order the segment enters them. Where it passes exactly through a
    /// corner it is blocked only when both cells beside the corner block
    /// (`corner_target`: unless the cell beyond the corner is `b`).
    pub fn line_clear(&self, a: Pos, b: Pos, corner_target: bool) -> bool {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (nx, ny) = (dx.abs() as i64, dy.abs() as i64);
        let (sx, sy) = (dx.signum(), dy.signum());
        let (mut ix, mut iy) = (0i64, 0i64);
        let (mut x, mut y) = a;
        while ix < nx || iy < ny {
            let lhs = (1 + 2 * ix) * ny;
            let rhs = (1 + 2 * iy) * nx;
            if lhs == rhs {
                let blocked = self.blocks((x + sx, y), a) && self.blocks((x, y + sy), a);
                x += sx;
                y += sy;
                ix += 1;
                iy += 1;
                if blocked && !(corner_target && (x, y) == b) {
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
            if self.blocks((x, y), a) {
                return false;
            }
        }
        true
    }

    fn extend_view(&self, origin: Pos, facing: Dir, rule: Rule, out: &mut Vec<Pos>) {
        self.cast(origin, facing, rule.centre_blockers, out);
        if !rule.edge_extension {
            return;
        }
        // ASSUMPTION: "at the edge of a wall, parallel to it" = a side
        // neighbour is wall, the cell ahead is open and its same-side
        // neighbour is open (the wall ends here). Then the view from the
        // cell ahead is added.
        let ahead = facing.step(origin);
        // A mouse standing right ahead stays a blocker: the extra view would be
        // cast from its own cell and look past it, so there is no extension then.
        let ahead_free = self.grid.idx(ahead).is_some_and(|i| self.mice[i] == 0);
        if self.grid.walkable(ahead) && ahead_free {
            let sides = if facing.is_horizontal() { [Dir::Up, Dir::Down] } else { [Dir::Left, Dir::Right] };
            let edge = sides.iter().any(|s| !self.grid.walkable(s.step(origin)) && self.grid.walkable(s.step(ahead)));
            if edge {
                self.cast(ahead, facing, rule.centre_blockers, out);
            }
        }
    }

    fn cast(&self, origin: Pos, facing: Dir, centre_blockers: bool, out: &mut Vec<Pos>) {
        let (fx, fy) = facing.delta();
        let front = |p: Pos| (p.0 - origin.0) * fx + (p.1 - origin.1) * fy >= 0;
        out.push(origin);
        for q in 0..4 {
            let tr = |depth: i64, col: i64| -> Pos {
                let (d, c) = (depth as i32, col as i32);
                match q {
                    0 => (origin.0 + c, origin.1 - d),
                    1 => (origin.0 + c, origin.1 + d),
                    2 => (origin.0 + d, origin.1 + c),
                    _ => (origin.0 - d, origin.1 + c),
                }
            };
            // quadrant entirely behind the head: skip
            let probe = tr(1, 0);
            if (probe.0 - origin.0) * fx + (probe.1 - origin.1) * fy < 0 {
                continue;
            }
            // rows: (depth, start=(num,den), end=(num,den))
            let mut stack: Vec<(i64, (i64, i64), (i64, i64))> = vec![(1, (-1, 1), (1, 1))];
            let max_depth = (self.grid.w.max(self.grid.h) as i64) + 2;
            while let Some((depth, mut start, end)) = stack.pop() {
                if depth > max_depth {
                    continue;
                }
                let min_col = floor_div(2 * depth * start.0 + start.1, 2 * start.1);
                let max_col = -floor_div(end.1 - 2 * depth * end.0, 2 * end.1);
                let mut prev: Option<bool> = None; // Some(is_wall)
                for col in min_col..=max_col {
                    let p = tr(depth, col);
                    let wall = self.blocks(p, origin);
                    let sym = col * start.1 >= depth * start.0 && col * end.1 <= depth * end.0;
                    if (sym || (wall && !centre_blockers)) && front(p) {
                        out.push(p);
                    }
                    if prev == Some(true) && !wall {
                        start = (2 * col - 1, 2 * depth);
                    }
                    if prev == Some(false) && wall {
                        stack.push((depth + 1, start, (2 * col - 1, 2 * depth)));
                    }
                    prev = Some(wall);
                }
                if prev == Some(false) {
                    stack.push((depth + 1, start, end));
                }
            }
        }
    }
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_grid(n: i32) -> Grid {
        let mut tiles = vec![Tile::Floor; (n * n) as usize];
        for i in 0..n {
            for (x, y) in [(i, 0), (i, n - 1), (0, i), (n - 1, i)] {
                tiles[(y * n + x) as usize] = Tile::Wall;
            }
        }
        Grid { w: n, h: n, tiles, center: (n / 2, n / 2), radius: n / 2, outer_ring: 0, mid_ring: 0, spawns: vec![] }
    }

    #[test]
    fn half_plane_with_sides_and_occlusion() {
        let mut g = open_grid(21);
        g.set((10, 6), Tile::Wall);
        let mice = vec![0u16; (21 * 21) as usize];
        let v = Vision { grid: &g, mice: &mice };
        let mut out = Vec::new();
        v.visible((10, 10), Dir::Up, &mut out);
        let s: std::collections::HashSet<Pos> = out.into_iter().collect();
        assert!(s.contains(&(1, 10)) && s.contains(&(19, 10)), "side cells");
        assert!(!s.contains(&(10, 11)), "behind");
        assert!(s.contains(&(10, 7)) && s.contains(&(10, 6)));
        assert!(!s.contains(&(10, 5)), "occluded by wall");
        assert!(s.contains(&(15, 2)));
    }

    #[test]
    fn mice_occlude() {
        let g = open_grid(21);
        let mut mice = vec![0u16; (21 * 21) as usize];
        mice[(10 * 21 + 13) as usize] = 1;
        let v = Vision { grid: &g, mice: &mice };
        let mut out = Vec::new();
        v.visible((10, 10), Dir::Right, &mut out);
        let s: std::collections::HashSet<Pos> = out.into_iter().collect();
        assert!(s.contains(&(13, 10)));
        assert!(!s.contains(&(14, 10)));
    }

    #[test]
    fn server_v2_rule_hides_walls_along_a_door_corridor() {
        // 18529 turn 1: a mouse in the start room, facing up, next to the door
        // corridor running left. The server showed the corridor and the walls
        // diagonal to the mouse, not the corridor's far side walls.
        let n = 30;
        let mut g = open_grid(n);
        for y in 0..n {
            for x in 0..n {
                g.set((x, y), Tile::Wall);
            }
        }
        for x in 5..=13 {
            g.set((x, 15), Tile::Floor);
        }
        for y in 14..=16 {
            for x in 11..=13 {
                g.set((x, y), Tile::Floor);
            }
        }
        let mice = vec![0u16; (n * n) as usize];
        let v = Vision { grid: &g, mice: &mice };
        let (mut old, mut new) = (Vec::new(), Vec::new());
        v.visible((11, 15), Dir::Up, &mut old);
        v.visible_with((11, 15), Dir::Up, Rule::SERVER_V2, &mut new);
        assert!(old.contains(&(7, 14)), "original rule shows the far side wall");
        assert!(!new.contains(&(7, 14)) && !new.contains(&(8, 14)));
        assert!(new.contains(&(10, 14)), "the diagonal wall stays");
        assert!(new.contains(&(5, 15)) && new.contains(&(4, 15)), "corridor and its end wall");
    }

    #[test]
    fn server_v2_rule_shows_a_diagonal_cell_behind_a_corner() {
        let mut g = open_grid(21);
        g.set((11, 10), Tile::Wall);
        g.set((10, 9), Tile::Wall);
        let mice = vec![0u16; (21 * 21) as usize];
        let v = Vision { grid: &g, mice: &mice };
        let mut out = Vec::new();
        v.visible_with((10, 10), Dir::Up, Rule::SERVER_V2, &mut out);
        assert!(out.contains(&(11, 9)), "diagonal neighbour through a closed corner");
        assert!(!out.contains(&(12, 8)), "but nothing beyond it");
    }
}
