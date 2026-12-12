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
        self.cast(origin, facing, out);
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
                self.cast(ahead, facing, out);
            }
        }
    }

    fn cast(&self, origin: Pos, facing: Dir, out: &mut Vec<Pos>) {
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
                    if (wall || sym) && front(p) {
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
}
