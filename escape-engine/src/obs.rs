//! Player observation in the exact /api/arena shape.
use crate::api::*;
use crate::engine::World;
use crate::model::*;
use std::collections::{BTreeSet, HashMap};

fn p2(p: Pos) -> P2 {
    [p.0, p.1]
}

pub fn mouse_dto(w: &World, m: &Mouse, enemy: bool, seen_by: Vec<String>) -> MouseDto {
    MouseDto {
        id: m.id.clone(),
        position: p2(m.pos),
        facing: m.facing.name().into(),
        hp: m.hp,
        speed: w.speed(m) as u32,
        pocket: Pocket { coins: m.coins, cheese: m.cheese },
        equipment: EquipDto { armor: m.eq.armor as u32, belt: m.eq.belt as u32, boots: m.eq.boots as u32, cap: m.eq.cap as u32 },
        dash_cooldown: m.dash_ready_at.saturating_sub(w.turn),
        immunity_turns: m.immunity,
        team_id: enemy.then(|| w.teams[m.team].id.clone()),
        seen_by: enemy.then_some(seen_by),
        walked: None,
    }
}

pub fn observe(w: &World, t: usize) -> Arena {
    let own: Vec<usize> = w.on_map(t).collect();
    let mut seen: BTreeSet<Pos> = BTreeSet::new();
    let mut by: HashMap<Pos, Vec<String>> = HashMap::new();
    for &m in &own {
        for &q in &w.vis[m] {
            seen.insert(q);
            by.entry(q).or_default().push(w.mice[m].id.clone());
        }
    }
    let mut a = Arena {
        round_id: w.round_id.clone(),
        turn_no: w.turn,
        next_turn_in: w.p.turn_ms as f64 / 1000.0,
        ..Default::default()
    };
    for &m in &own {
        a.mice.push(mouse_dto(w, &w.mice[m], false, vec![]));
    }
    for (i, m) in w.mice.iter().enumerate().filter(|(_, m)| m.alive && m.team != t) {
        if let Some(s) = by.get(&m.pos) {
            let mut dto = mouse_dto(w, m, true, s.clone());
            if w.p.server_wire {
                dto.walked = w.last_walked.get(&i).map(|v| v.iter().map(|&q| p2(q)).collect());
            }
            a.enemy.push(dto);
        }
    }
    for &q in &seen {
        let tile = w.grid.tile(q);
        if tile.walkable() {
            a.cells.push(p2(q));
        } else {
            a.walls.push(p2(q));
        }
        // CONFIRMED on the test server (2026-12-11, 297 frames with coins, 470
        // with cheese): both come as [x, y] without an amount. local-123 keeps
        // the OpenAPI form [x, y, n] of the sol-selection-100 experiment.
        if let Some(&n) = w.coins.get(&q) {
            let amount = (!w.p.server_wire).then_some(n);
            a.coins.push(Pile { position: p2(q), amount });
        }
        if let Some(&n) = w.cheese.get(&q) {
            let amount = (!w.p.server_wire).then_some(n);
            a.cheese.push(Pile { position: p2(q), amount });
        }
        if w.bags.contains_key(&q) {
            // contents of a bag are hidden from everybody: position only
            a.bags.push(BagDto { position: p2(q), ..Default::default() });
        }
        if let Some(g) = w.items.get(&q) {
            if g[Item::Boots.idx()] > 0 {
                a.boots.push(p2(q));
            }
            if g[Item::Belt.idx()] > 0 {
                a.belts.push(p2(q));
            }
            if g[Item::Armor.idx()] > 0 {
                a.armors.push(p2(q));
            }
            if g[Item::Cap.idx()] > 0 {
                a.caps.push(p2(q));
            }
        }
    }
    for b in &w.balls {
        if seen.contains(&b.pos) {
            a.traps.push(BallDto { kind: "ball".into(), position: p2(b.pos), facing: b.dir.name().into(), active: b.active_from <= w.turn });
        }
    }
    a.trap_events = w.teams[t].last_trap_events.clone();
    a.moves = w.teams[t].last_moves.clone();
    a
}

/// Local engine data that the live API does not (yet, as far as confirmed)
/// carry in `/api/arena`. Kept apart from the wire DTO on purpose.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct LocalView {
    pub arena: Arena,
    /// last 4 walked cells of each enemy the team sees now (rules: known for a
    /// visible enemy; wire format unconfirmed)
    pub enemy_trails: std::collections::BTreeMap<String, Vec<Pos>>,
    /// own mice that left the map on the last turn and why:
    /// evacuated / dead / recalled. Emitted only after the turn it happened.
    pub outcomes: Vec<MouseOutcome>,
}

pub fn observe_local(w: &World, t: usize) -> LocalView {
    let arena = observe(w, t);
    let enemy_trails = arena
        .enemy
        .iter()
        .filter_map(|e| w.mice.iter().find(|m| m.id == e.id).map(|m| (e.id.clone(), m.trail.clone())))
        .collect();
    LocalView { arena, enemy_trails, outcomes: w.teams[t].last_outcomes.clone() }
}
