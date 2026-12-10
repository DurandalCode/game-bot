use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, BufRead, Write};
use std::time::Instant;

fn review(job: &Value) -> Value {
    let mut groups: BTreeMap<(&str, i64), BTreeMap<i64, &str>> = BTreeMap::new();
    if let Some(evidence) = job["case"]["evidence"].as_object() {
        for (id, row) in evidence {
            if let (Some(key), Some(value), Some(tick)) =
                (row["key"].as_str(), row["value"].as_i64(), row["tick"].as_i64())
            {
                groups.entry((key, value)).or_default().insert(tick, id);
            }
        }
    }
    let changes: Vec<_> = groups
        .into_iter()
        .filter_map(|((key, value), samples)| {
            (samples.len() >= 2 && job["case"]["estimates"][key].as_i64() != Some(value)).then(|| {
                json!({"key": key, "value": value, "evidence": samples.values().collect::<Vec<_>>()})
            })
        })
        .collect();
    json!({"decision": {
        "changes": changes,
        "reason": "Matched the same settlement value on distinct ticks; pending independent holdout."
    }})
}

type Point = (i64, i64);

fn point(row: &Value) -> Option<Point> {
    Some((row[0].as_i64()?, row[1].as_i64()?))
}

fn connected(home: Point, sites: &BTreeMap<Point, i64>) -> BTreeSet<Point> {
    let mut seen = BTreeSet::from([home]);
    let mut queue = VecDeque::from([home]);
    while let Some((x, y)) = queue.pop_front() {
        for p in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if sites.contains_key(&p) && seen.insert(p) {
                queue.push_back(p);
            }
        }
    }
    seen
}

struct Terrain {
    payout: i64,
    wear_interval: i64,
    wear_phase: i64,
}

fn rollout(
    mut sites: BTreeMap<Point, i64>,
    terrain: &BTreeMap<Point, Terrain>,
    home: Point,
    tick: i64,
    plan: &Value,
) -> (i64, i64) {
    if let Some(target) = point(&plan["at"]) {
        match plan["action"].as_str() {
            Some("link") => {
                sites.insert(target, 10);
            }
            Some("service") => {
                if let Some(integrity) = sites.get_mut(&target) {
                    *integrity = (*integrity + 5).min(10);
                }
            }
            _ => {}
        }
    }
    let mut one = 0;
    let mut three = 0;
    for offset in 0..3 {
        sites.retain(|p, hp| {
            let cell = &terrain[p];
            if *p != home && (tick + offset + cell.wear_phase) % cell.wear_interval == 0 {
                *hp -= 2;
            }
            *hp > 0
        });
        let network = connected(home, &sites);
        sites.retain(|p, _| network.contains(p));
        let payout: i64 = network.iter().map(|p| terrain[p].payout).sum();
        three += payout;
        if offset == 0 {
            one = payout;
        }
    }
    (one, three)
}

fn shadow(job: &Value) -> Value {
    let Some(home) = point(&job["home"]) else {
        return json!({"error": "missing home"});
    };
    let Some(tick) = job["tick"].as_i64() else {
        return json!({"error": "missing tick"});
    };
    let sites: BTreeMap<_, _> = job["sites"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((point(row)?, row[2].as_i64()?)))
        .collect();
    let terrain: BTreeMap<_, _> = job["terrain"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let kind = row[2].as_str()?;
            Some((point(row)?, Terrain {
                payout: job["estimates"][format!("{kind}_yield")].as_i64()?,
                wear_interval: row[3].as_i64()?.max(1),
                wear_phase: row[4].as_i64()?,
            }))
        })
        .collect();
    let hold = rollout(sites.clone(), &terrain, home, tick, &Value::Null);
    let projections: Vec<_> = job["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, plan)| {
            let predicted = rollout(sites.clone(), &terrain, home, tick, plan);
            json!({"index": index, "one": predicted.0 - hold.0, "three": predicted.1 - hold.1})
        })
        .collect();
    json!({"projections": projections})
}

pub fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let start = Instant::now();
        let request: Value = serde_json::from_str(&line?)?;
        let mut response = match request["job"].as_str() {
            Some("review") => review(&request),
            Some("shadow") => shadow(&request),
            _ => json!({"error": "unknown job"}),
        };
        response["source"] = json!("rust");
        response["worker_us"] = json!(start.elapsed().as_secs_f64() * 1_000_000.0);
        serde_json::to_writer(&mut stdout, &response)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}
