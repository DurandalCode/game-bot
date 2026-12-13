//! Offline shadow decisions. Never credit an unplayed alternative with a delivery.
use super::*;
use crate::{
    api::{Command, MouseCmd},
    map::Grid,
    model::{Dir, Tile},
    vision::{Rule, Vision},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
};

#[test]
fn flex_checks_the_new_room_and_never_switches_a_live_party() {
    let mut t = Tide::new(Timing::Flex);
    let mut a = Arena {
        round_id: "r".into(),
        turn_no: 761,
        mice: (0..7)
            .map(|k| crate::api::MouseDto {
                id: k.to_string(),
                position: [408 + k, 10],
                hp: 100,
                speed: 8,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    t.decide(&a, [823; 2], 140);
    assert!(t.exploring());
    for m in &mut a.mice {
        m.position = [128, 128];
    }
    a.turn_no += 1;
    t.decide(&a, [823; 2], 139);
    assert!(t.exploring());
    for m in &mut a.mice {
        m.id.push('x');
    }
    t.decide(&a, [823; 2], 138);
    assert!(!t.exploring());
}

fn order<'a>(cmd: &'a [MouseCmd], id: &str) -> Option<&'a MouseCmd> {
    cmd.iter().find(|m| m.id == id)
}

#[test]
#[ignore = "read only local journal, set ESCAPE_JOURNAL and ESCAPE_ROUND"]
fn shadow_drive() {
    let file = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
    let id = std::env::var("ESCAPE_ROUND").unwrap();
    let flex_from = std::env::var("ESCAPE_FLEX_FROM")
        .ok()
        .map(|t| t.parse::<u32>().unwrap());
    let mut frames = std::collections::BTreeMap::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains(&id) || !line.contains("\"turn\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if row["event"] != "turn" || row["round_id"] != id {
            continue;
        }
        let mut wire = row["observation"].clone();
        assert_eq!(wire["size"], serde_json::json!([823, 823]));
        for mv in wire
            .get_mut("moves")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            mv.as_object_mut()
                .unwrap()
                .entry("alive")
                .or_insert(Value::Bool(true));
        }
        let legacy = Arena::parse(&wire).unwrap();
        for b in wire
            .get_mut("traps")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if b["type"] == "ball" {
                b.as_object_mut()
                    .unwrap()
                    .entry("active")
                    .or_insert(Value::Bool(true));
            }
        }
        let fixed = Arena::parse(&wire).unwrap();
        let actual: Command = match row["action"].as_str().unwrap() {
            "wait" => Command::default(),
            s => serde_json::from_str(s).unwrap(),
        };
        frames.insert(legacy.turn_no, (legacy, fixed, actual));
    }
    assert!(!frames.is_empty());
    let mut grid = Grid {
        w: 823,
        h: 823,
        tiles: vec![Tile::Unknown; 823 * 823],
        center: (411, 411),
        radius: 405,
        outer_ring: 393,
        mid_ring: 196,
        spawns: vec![],
    };
    for (a, _, _) in frames.values() {
        for &[x, y] in &a.cells {
            grid.set((x, y), Tile::Floor);
        }
        for &[x, y] in &a.walls {
            grid.set((x, y), Tile::Wall);
        }
    }
    let mut occ = vec![0; 823 * 823];
    if let Some(first) = flex_from {
        frames.retain(|&t, _| t >= first);
    }
    let timing = if flex_from.is_some() {
        Timing::Flex
    } else {
        Timing::Drive26
    };
    let mut old = Tide::new(timing);
    let mut flex = Tide::new(Timing::Flex);
    let mut reflect = Tide::new(Timing::Reflect);
    let mut pilot = Tide::new(Timing::Pilot);
    let mut porter = Tide::new(Timing::Porter);
    let mut changes = 0;
    let mut chart = Tide::new(Timing::Chart);
    let mut rescue = Tide::new(Timing::Rescue);
    let mut beacon = Tide::new(Timing::Beacon);
    let (mut charts, mut beacons) = (0, 0);
    let mut drive = Tide::new(timing);
    let mut top = Tide::new(Timing::Speed(Dispatch::Topup));
    let (mut mismatch, mut ball, mut topup, mut early) = (0, 0, 0, 0);
    let (mut seen, mut missed, mut extra) = (0, 0, 0);
    let mut walls = HashSet::new();
    let mut totals = [0; 10];
    for (&turn, (a, b, actual)) in &frames {
        let left = 901 - turn;
        let baseline = old.decide(a, [823; 2], left);
        let patched = drive.decide(b, [823; 2], left);
        let candidate = top.decide(b, [823; 2], left);
        let inferred = chart.decide(b, [823; 2], left);
        let ordinary = flex.decide(b, [823; 2], left);
        let robust = reflect.decide(b, [823; 2], left);
        let tested = pilot.decide(b, [823; 2], left);
        let carried = porter.decide(b, [823; 2], left);
        for (i, m) in b.mice.iter().enumerate() {
            let path = order(&carried.mice, &m.id)
                .and_then(|o| o.path.as_deref())
                .unwrap_or_default();
            println!("PORTER {turn} {} {path:?}", i + 1);
        }
        for (i, m) in b.mice.iter().enumerate() {
            let path = order(&tested.mice, &m.id)
                .and_then(|o| o.path.as_deref())
                .unwrap_or_default();
            println!("PILOT {turn} {} {path:?}", i + 1);
        }
        if ordinary.mice != robust.mice || ordinary.recall != robust.recall {
            changes += 1;
            for (i, m) in b.mice.iter().enumerate() {
                let x = order(&ordinary.mice, &m.id);
                let y = order(&robust.mice, &m.id);
                if x != y {
                    println!(
                        "REFLECT t={turn} mouse={} pos={:?} old={:?} new={:?}",
                        i + 1,
                        m.position,
                        x.and_then(|m| m.path.as_ref()),
                        y.and_then(|m| m.path.as_ref())
                    );
                }
            }
        }
        let saved = rescue.decide(b, [823; 2], left);
        let protected = beacon.decide(b, [823; 2], left);
        if drive.exploring() {
            walls.extend(b.walls.iter().copied());
            // Use only known walls for the same six-step forecast across policies.
            let mut lane = HashSet::new();
            for trap in b.traps.iter().filter(|t| t.kind == "ball" && t.active) {
                let Some(mut dir) = Dir::parse(&trap.facing) else {
                    continue;
                };
                let mut p = trap.position;
                lane.insert(p);
                for _ in 0..6 {
                    let advance = |d: Dir| {
                        let (x, y) = d.delta();
                        let q = [p[0] + x, p[1] + y];
                        (!walls.contains(&q) && q != [411, 411]).then_some(q)
                    };
                    let Some(q) = advance(dir).or_else(|| {
                        dir = dir.opposite();
                        advance(dir)
                    }) else {
                        break;
                    };
                    p = q;
                    lane.insert(p);
                }
            }
            for (i, cmd) in [
                &baseline, &patched, &candidate, &inferred, &protected, &saved, &ordinary, &robust,
                &tested, &carried,
            ]
            .into_iter()
            .enumerate()
            {
                totals[i] += cmd
                    .mice
                    .iter()
                    .filter(|m| {
                        m.path
                            .as_ref()
                            .is_some_and(|path| path.iter().any(|q| lane.contains(q)))
                    })
                    .count();
            }
            charts += usize::from(inferred.mice != candidate.mice);
            beacons += usize::from(protected.mice != inferred.mice);
        }
        if drive.exploring() && (saved.mice != protected.mice || saved.recall != protected.recall) {
            println!(
                "RESCUE t={turn} recall={} vs {} path={:?} vs {:?}",
                saved.recall,
                protected.recall,
                saved.mice.first().and_then(|m| m.path.as_ref()),
                protected.mice.first().and_then(|m| m.path.as_ref())
            );
        }
        let replay = if flex_from.is_some() {
            &patched
        } else {
            &baseline
        };
        if replay.mice != actual.mice || replay.recall != actual.recall {
            mismatch += 1;
        }
        if patched.mice != baseline.mice || patched.recall != baseline.recall {
            ball += 1;
            for (i, m) in b.mice.iter().enumerate() {
                let x = order(&baseline.mice, &m.id);
                let y = order(&patched.mice, &m.id);
                if x != y {
                    println!(
                        "BALL t={turn} mouse={} pos={:?} old={:?} new={:?}",
                        i + 1,
                        m.position,
                        x.and_then(|m| m.path.as_ref()),
                        y.and_then(|m| m.path.as_ref())
                    );
                }
            }
        }
        if drive.exploring()
            && (candidate.mice != patched.mice || candidate.recall != patched.recall)
        {
            topup += 1;
            for (i, m) in b.mice.iter().enumerate() {
                let x = order(&patched.mice, &m.id);
                let y = order(&candidate.mice, &m.id);
                if x != y {
                    let end =
                        |c: Option<&MouseCmd>| c.and_then(|o| o.path.as_ref()?.last().copied());
                    println!(
                        "TOPUP t={turn} mouse={} pos={:?} hp={} coins={} drive={:?} topup={:?}",
                        i + 1,
                        m.position,
                        m.hp,
                        m.pocket.coins,
                        end(x),
                        end(y)
                    );
                }
            }
        }
        if drive.exploring() && !a.mice.is_empty() {
            early += 1;
        }
        for policy in [
            &mut old,
            &mut drive,
            &mut top,
            &mut chart,
            &mut beacon,
            &mut rescue,
            &mut flex,
            &mut reflect,
            &mut pilot,
            &mut porter,
        ] {
            // Otherwise a result with an equal requested length could mark
            // an alternative's untraversed cells as safe.
            policy.courier.recorded_paths(&actual.mice);
        }
        let positions = || {
            b.mice
                .iter()
                .chain(&b.enemy)
                .map(|m| grid.idx((m.position[0], m.position[1])).unwrap())
        };
        for i in positions() {
            occ[i] = 1;
        }
        let vision = Vision {
            grid: &grid,
            mice: &occ,
        };
        let mut predicted = Vec::new();
        for m in &b.mice {
            vision.visible_with(
                (m.position[0], m.position[1]),
                Dir::parse(&m.facing).unwrap(),
                Rule::SERVER_V2,
                &mut predicted,
            );
        }
        let known: HashSet<_> = predicted
            .into_iter()
            .filter(|&p| grid.tile(p) != Tile::Unknown)
            .collect();
        let real: HashSet<_> = b
            .cells
            .iter()
            .chain(&b.walls)
            .map(|p| (p[0], p[1]))
            .collect();
        seen += real.len();
        missed += real.difference(&known).count();
        extra += known.difference(&real).count();
        for i in positions() {
            occ[i] = 0;
        }
    }
    println!("PATHS crossing current predicted lanes [unpatched, fix, topup, chart, beacon, rescue, flex, reflect, pilot, porter] {totals:?}");
    println!("AUDIT frames={} active_escape={early} mismatch={mismatch} flex_from={flex_from:?} reflect_changed={changes} ball_changed={ball} topup_changed={topup} chart={charts} beacon={beacons} vision={seen} missed={missed} extra={extra}",frames.len());
}
