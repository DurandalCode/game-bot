//! Use the last few visible enemy steps as additional, shared terrain samples.
//! A walk through a tile is weaker evidence than our own trap events: unknown
//! cooldowns can hide a trap. Never use a track to clear a hazard or an item.
use super::*;

impl Courier2 {
    pub(super) fn scout_tracks(&mut self, a: &Arena) {
        for enemy in &a.enemy {
            let Some(path) = enemy.walked.as_deref() else {
                continue;
            };
            // A teleport can separate the reported endpoint from the walk.
            if !(2..=4).contains(&path.len())
                || path.last() != Some(&enemy.position)
                || path.iter().any(|&p| !self.inside(p))
                || path
                    .windows(2)
                    .any(|s| s[0][0].abs_diff(s[1][0]) + s[0][1].abs_diff(s[1][1]) != 1)
            {
                continue;
            }
            for (step, &p) in path.iter().enumerate() {
                // Spawn entrances can be open to the enemy but closed to us.
                if self.radius(p) >= self.center()[0] - 16 {
                    continue;
                }
                let i = self.idx(p);
                let cell = &mut self.cells[i];
                if cell.terrain == UNKNOWN {
                    cell.terrain = PASSAGE;
                }
                // A trap may have interrupted the last step. The first point
                // could simply be where the enemy started its turn.
                if step != 0
                    && step + 1 < path.len()
                    && cell.terrain == PASSAGE
                    && cell.loot == 0
                    && cell.hatch == 0
                {
                    cell.crossed = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &[P2], position: P2) -> Arena {
        Arena {
            enemy: vec![MouseDto {
                position,
                walked: Some(path.to_vec()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn only_intermediate_enemy_steps_reduce_route_risk() {
        let path = [[40, 50], [41, 50], [42, 50], [42, 51]];
        let a = track(&path, path[3]);
        let mut b = Courier2::default();
        b.init(&a, [101; 2]);
        b.scout_tracks(&a);
        let cells = path.map(|p| b.cells[b.idx(p)]);
        assert!(cells.iter().all(|c| c.terrain == PASSAGE));
        assert_eq!(cells.map(|c| c.crossed), [false, true, true, false]);
    }

    #[test]
    fn reject_jumps_and_keep_own_hazards_and_items() {
        let path = [[40, 50], [41, 50], [42, 50], [42, 51]];
        let mut b = Courier2::default();
        b.init(&Arena::default(), [101; 2]);
        b.scout_tracks(&track(&path, [44, 51]));
        b.scout_tracks(&track(&[path[0], path[2], path[3]], path[3]));
        assert_eq!(b.cells[b.idx(path[0])].terrain, UNKNOWN);
        let [door, trap, bag, wall] = path.map(|p| b.idx(p));
        b.cells[door].terrain = DOOR;
        b.cells[trap].hatch = 7;
        b.cells[bag].loot = BAG;
        b.cells[wall].terrain = WALL;
        b.scout_tracks(&track(&path, path[3]));
        assert_eq!(b.cells[door].terrain, DOOR);
        assert_eq!(b.cells[trap].hatch, 7);
        assert!(!b.cells[trap].crossed);
        assert_eq!(b.cells[bag].loot, BAG);
        assert!(!b.cells[bag].crossed);
        assert_eq!(b.cells[wall].terrain, WALL);
    }
}
