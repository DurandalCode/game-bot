//! 3D grid geometry shared by mechanics.

use serde_json::{json, Value};

pub type Point = [i32; 3];
pub type Size = [i32; 3];

/// Direction names in the same order as the Python `DIRECTIONS` dict.
pub const DIRECTIONS: [(&str, Point); 6] = [
    ("x+", [1, 0, 0]),
    ("x-", [-1, 0, 0]),
    ("y+", [0, 1, 0]),
    ("y-", [0, -1, 0]),
    ("z+", [0, 0, 1]),
    ("z-", [0, 0, -1]),
];

pub fn direction(name: &str) -> Option<Point> {
    DIRECTIONS.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

pub fn add(p: Point, d: Point) -> Point {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}

/// Destination of a step; with `wrap` only the horizontal (x, y) edges connect.
pub fn destination(p: Point, d: Point, size: Size, wrap: bool) -> Point {
    let q = add(p, d);
    if wrap {
        [q[0].rem_euclid(size[0]), q[1].rem_euclid(size[1]), q[2]]
    } else {
        q
    }
}

pub fn inside(p: Point, size: Size) -> bool {
    (0..3).all(|i| p[i] >= 0 && p[i] < size[i])
}

pub fn distance(a: Point, b: Point, size: Size, wrap: bool) -> i32 {
    let mut dx = (a[0] - b[0]).abs();
    let mut dy = (a[1] - b[1]).abs();
    let dz = (a[2] - b[2]).abs();
    if wrap {
        dx = dx.min(size[0] - dx);
        dy = dy.min(size[1] - dy);
    }
    dx + dy + dz
}

pub fn manhattan(a: Point, b: Point) -> i32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()
}

/// Row-major index in Python's `cells` order (x outer, then y, then z).
pub fn linear(p: Point, size: Size) -> u64 {
    ((p[0] as u64) * size[1] as u64 + p[1] as u64) * size[2] as u64 + p[2] as u64
}

pub fn unlinear(i: u64, size: Size) -> Point {
    let z = (i % size[2] as u64) as i32;
    let rest = i / size[2] as u64;
    let y = (rest % size[1] as u64) as i32;
    let x = (rest / size[1] as u64) as i32;
    [x, y, z]
}

pub fn cell_count(size: Size) -> u64 {
    size.iter().map(|v| *v as u64).product()
}

/// Offsets with Manhattan norm at most `radius`, sorted.
pub fn ball_offsets(radius: i32) -> Vec<Point> {
    let mut out = Vec::new();
    for dx in -radius..=radius {
        let ry = radius - dx.abs();
        for dy in -ry..=ry {
            let rz = ry - dy.abs();
            for dz in -rz..=rz {
                out.push([dx, dy, dz]);
            }
        }
    }
    out
}

pub fn pjson(p: Point) -> Value {
    json!([p[0], p[1], p[2]])
}

pub fn parse_point(v: &Value) -> Option<Point> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([
        a[0].as_i64()? as i32,
        a[1].as_i64()? as i32,
        a[2].as_i64()? as i32,
    ])
}

/// Cells not in `blocked`, enumerated lazily in Python's `cells` order.
/// `blocked` must be sorted linear indices of in-bounds cells without duplicates.
pub struct FreeIndex<'a> {
    pub size: Size,
    pub blocked: &'a [u64],
}

impl FreeIndex<'_> {
    pub fn len(&self) -> u64 {
        cell_count(self.size) - self.blocked.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `k`-th free cell (0-based) in cells order.
    pub fn nth(&self, k: u64) -> Point {
        // blocked[i] - i is non-decreasing: the number of free cells before blocked[i].
        let mut lo = 0usize;
        let mut hi = self.blocked.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.blocked[mid] - mid as u64 <= k {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        unlinear(k + lo as u64, self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nth_free_skips_blocked() {
        let size = [2, 2, 2];
        let blocked = vec![0, 3, 4];
        let idx = FreeIndex {
            size,
            blocked: &blocked,
        };
        let free: Vec<u64> = (0..idx.len()).map(|k| linear(idx.nth(k), size)).collect();
        assert_eq!(free, vec![1, 2, 5, 6, 7]);
    }

    #[test]
    fn ball_size() {
        assert_eq!(ball_offsets(8).len(), 833);
        assert_eq!(ball_offsets(7).len(), 575);
    }
}
