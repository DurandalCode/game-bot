use super::*;

fn fact<T>(value: T, turn: i32, source: Source) -> Fact<T> {
    Fact {
        value,
        turn,
        source,
    }
}
impl WorldModel {
    pub fn terrain(&self, p: Pos) -> Terrain {
        self.tiles.get(&p).map_or(Terrain::Unknown, |f| f.value)
    }
    pub fn geometry(&self, p: Pos) -> Option<&Fact<Terrain>> {
        self.tiles.get(&p)
    }
    /// Last explicit terrain classification. Unlabelled floor reports only
    /// refresh passability, available through geometry().
    pub fn classification(&self, p: Pos) -> Option<&Fact<Terrain>> {
        self.labels.get(&p)
    }
    pub fn resources(&self, p: Pos) -> Option<&Fact<Vec<(Resource, i32)>>> {
        self.loot.get(&p)
    }
    pub fn bag(&self, p: Pos) -> Option<&Fact<()>> {
        self.bags.get(&p)
    }
    pub fn enemy(&self, id: &str) -> Option<&Fact<Enemy>> {
        self.enemies.get(id)
    }
    pub fn ball(&self, id: &str) -> Option<&Fact<Ball>> {
        self.balls.get(id)
    }
    pub fn trap(&self, p: Pos) -> Option<&Fact<Stationary>> {
        self.traps.get(&p)
    }
    pub fn trap_active(&self, p: Pos, t: i32) -> bool {
        self.trap(p).is_some_and(|f| t.saturating_sub(f.turn) >= 6)
    }
    pub fn exit(&self) -> Option<Pos> {
        self.exit
    }
    fn update_tile(&mut self, p: Pos, mut t: Terrain, unlabelled: bool, turn: i32, source: Source) {
        let marker = matches!(t, Terrain::Spawn | Terrain::Exit);
        let older = self.geometry(p).is_some_and(|f| f.turn > turn);
        if t == Terrain::Unknown
            || (older
                && (!marker
                    || self.terrain(p) == Terrain::Wall
                    || self.classification(p).is_some_and(|f| f.turn > turn)))
        {
            return;
        }
        let explicit = !(unlabelled && t == Terrain::Floor);
        if !explicit && matches!(self.terrain(p), Terrain::Spawn | Terrain::Exit) {
            t = self.terrain(p);
        }
        if t == Terrain::Exit {
            if let Some(other) = self.exit.filter(|q| *q != p) {
                if self.labels[&other].turn > turn {
                    return;
                }
                self.labels
                    .insert(other, fact(Terrain::Floor, turn, source));
                self.tiles
                    .entry(other)
                    .and_modify(|f| f.value = Terrain::Floor);
            }
            self.exit = Some(p);
        } else if self.exit == Some(p) {
            self.exit = None;
        }
        if t == Terrain::Wall {
            self.bags.remove(&p);
            self.loot.remove(&p);
            self.traps.remove(&p);
        }
        if explicit {
            self.labels.insert(p, fact(t, turn, source));
        }
        if older {
            self.tiles.get_mut(&p).unwrap().value = t;
        } else {
            self.tiles.insert(p, fact(t, turn, source));
        }
    }
    pub(super) fn observe(&mut self, o: Observation) -> Result<(), Ignored> {
        if self.round.as_ref() == Some(&o.round_id) {
            if o.turn == self.now {
                return Err(Ignored::Duplicate);
            }
            if o.turn < self.now {
                return Err(Ignored::Late);
            }
        } else {
            if self.retired.contains(&o.round_id) {
                return Err(Ignored::RetiredRound);
            }
            let mut retired = std::mem::take(&mut self.retired);
            retired.extend(self.round.take());
            *self = Self {
                round: Some(o.round_id),
                retired,
                ..Self::default()
            };
        }
        self.trip = o.trip_id;
        self.now = o.turn;
        self.score = o.score;
        self.remaining = o.remaining.max(0);
        // Apply historical facts first. A collision, or a gap between requested
        // and actual endpoint, never changes a tile to Wall.
        for m in o.moves.into_iter().filter(|m| m.turn <= o.turn) {
            for p in m.crossed {
                self.update_tile(p, Terrain::Floor, true, m.turn, Source::Movement)
            }
            if let Some(p) = m.confirmed_wall {
                self.update_tile(p, Terrain::Wall, false, m.turn, Source::Movement)
            }
        }
        for e in o.triggers.into_iter().filter(|e| e.turn <= o.turn) {
            if self.traps.get(&e.pos).is_some_and(|t| t.turn > e.turn)
                || self
                    .geometry(e.pos)
                    .is_some_and(|t| t.value == Terrain::Wall && t.turn >= e.turn)
            {
                continue;
            }
            self.traps
                .insert(e.pos, fact(e.trap, e.turn, Source::TrapEvent));
            self.update_tile(e.pos, Terrain::Floor, true, e.turn, Source::TrapEvent);
        }
        for r in o.landmarks.into_iter().filter(|r| r.turn <= o.turn) {
            let t = match r.landmark {
                Landmark::Spawn => Terrain::Spawn,
                Landmark::Exit => Terrain::Exit,
            };
            self.update_tile(r.pos, t, false, r.turn, Source::Outcome);
        }
        let mut visible = BTreeSet::new();
        for v in o.visible {
            if v.terrain == Terrain::Unknown {
                continue;
            }
            visible.insert(v.pos);
            self.update_tile(v.pos, v.terrain, v.unlabelled, o.turn, Source::Vision);
            if v.terrain == Terrain::Wall {
                continue;
            }
            let piles: Vec<_> = v.loot.into_iter().filter(|(_, n)| *n > 0).collect();
            if piles.is_empty() {
                self.loot.remove(&v.pos);
            } else {
                self.loot.insert(v.pos, fact(piles, o.turn, Source::Vision));
            }
            if v.bag {
                self.bags.insert(v.pos, fact((), o.turn, Source::Vision));
            } else {
                self.bags.remove(&v.pos);
            }
        }
        self.enemies.retain(|_, f| !visible.contains(&f.value.pos));
        self.balls.retain(|_, f| !visible.contains(&f.value.pos));
        for e in o.enemies {
            self.enemies
                .insert(e.id.clone(), fact(e, o.turn, Source::Vision));
        }
        for b in o.balls {
            self.balls
                .insert(b.id.clone(), fact(b, o.turn, Source::Vision));
        }
        self.mice = o.mice.into_iter().filter(|a| a.mouse.hp > 0).collect();
        self.mice.sort_by(|a, b| a.mouse.id.cmp(&b.mouse.id));
        for i in 0..self.mice.len() {
            let p = self.mice[i].mouse.pos;
            self.poses.insert((p, self.mice[i].facing), o.turn);
            if !visible.contains(&p) {
                self.update_tile(p, Terrain::Floor, true, o.turn, Source::OwnPosition)
            }
        }
        if let Some(p) = o.spawn_anchor {
            if !self.anchors.contains_key(&self.trip) {
                self.anchors.insert(self.trip.clone(), p);
                if !matches!(self.terrain(p), Terrain::Wall | Terrain::Exit) {
                    self.update_tile(p, Terrain::Spawn, false, o.turn, Source::SpawnReport);
                }
            }
        }
        Ok(())
    }
    /// Least-squares circle through distinct *observed* expedition spawn anchors.
    /// Reject narrow arcs, nearly collinear points, and large radial residuals.
    /// Coordinates are floating point. This never marks any cell as an exit.
    pub fn center_hint(&self) -> Option<((f64, f64), f64)> {
        let points: BTreeSet<_> = self.anchors.values().copied().collect();
        if points.len() < 3 {
            return None;
        }
        let n = points.len() as f64;
        let x = points.iter().map(|p| f64::from(p.0)).sum::<f64>() / n;
        let y = points.iter().map(|p| f64::from(p.1)).sum::<f64>() / n;
        let (mut xx, mut xy, mut yy, mut a, mut b) = (0., 0., 0., 0., 0.);
        for &(i, j) in &points {
            let (u, v) = (f64::from(i) - x, f64::from(j) - y);
            let q = (u * u + v * v) * 0.5;
            xx += u * u;
            xy += u * v;
            yy += v * v;
            a += u * q;
            b += v * q;
        }
        let det = xx * yy - xy * xy;
        if det <= 0.015 * (xx + yy).powi(2) {
            return None;
        }
        let c = (x + (yy * a - xy * b) / det, y + (xx * b - xy * a) / det);
        let radii: Vec<_> = points
            .iter()
            .map(|p| (f64::from(p.0) - c.0).hypot(f64::from(p.1) - c.1))
            .collect();
        let r = radii.iter().sum::<f64>() / n;
        if (x - c.0).hypot(y - c.1) > 0.8 * r || radii.iter().any(|d| (d - r).abs() > 0.2 * r) {
            None
        } else {
            Some((c, r))
        }
    }
    pub(super) fn edge(&self, a: Pos, b: Pos) -> bool {
        match self.terrain(b) {
            Terrain::Unknown | Terrain::Wall => false,
            Terrain::Spawn => self.terrain(a) == Terrain::Spawn,
            _ => true,
        }
    }
}
