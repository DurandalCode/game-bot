//! Experimental local-only decision bridge. No network or credentials.
use escape_bench::{api::{Arena, Command}, engine::{TeamCmd, World}, map::generate, model::Rng, navigator::Navigator, obs::observe, params::Params};
use serde_json::{json, Value};
use std::{io::{self, BufRead, Write}, sync::mpsc, time::{Duration, Instant}};

fn validate(v: Value, a: &Arena) -> Result<TeamCmd, &'static str> {
    let c: Command = serde_json::from_value(v).map_err(|_| "malformed")?;
    if c.round_id.as_deref() != Some(&a.round_id) || c.turn_no != Some(a.turn_no) { return Err("stale"); }
    if c.recall || c.change_respawn || c.mice.len() != a.mice.len() { return Err("unsupported command"); }
    let mut ids = std::collections::HashSet::new();
    for m in &c.mice {
        let own = a.mice.iter().find(|x| x.id == m.id).ok_or("unknown mouse")?;
        if !ids.insert(&m.id) || m.heal.is_some() || m.target.is_some() || m.boost || !m.equip.is_empty() || m.facing.is_some() { return Err("unsupported command"); }
        let path = m.path.as_ref().ok_or("missing path")?;
        if path.len() > own.speed as usize { return Err("path too long"); }
        let mut prev = own.position;
        for p in path {
            if (p[0] - prev[0]).abs() + (p[1] - prev[1]).abs() != 1 || !a.cells.contains(p) || a.walls.contains(p) { return Err("invalid path"); }
            prev = *p;
        }
    }
    Ok(TeamCmd { recall: false, mice: c.mice })
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let deadline: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let turns: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2).min(5);
    let p = Params::default(); let seed = 41;
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), g.grid, seed ^ 42341, "terra-local-41".into());
    w.coins.extend(g.coins); w.cheese.extend(g.cheese); w.traps = g.traps; w.balls = g.balls;
    for (q, it) in g.items { w.items.entry(q).or_insert([0;4])[it.idx()] += 1; }
    let t = w.add_team("t0", "terra"); assert!(w.spawn(t)); w.refresh_vision();
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || for line in io::stdin().lock().lines() { match line { Ok(s) => if tx.send(s).is_err() { break }, Err(_) => break } });
    let mut nav = Navigator::default();
    for _ in 0..turns {
        let a = observe(&w, t); let start = Instant::now();
        println!("{}", json!({"type":"request","deadline_ms":deadline,"observation":a})); io::stdout().flush().unwrap();
        let until = start + Duration::from_millis(deadline); let mut reason = "deadline";
        let cmd = loop {
            let remaining = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(line) => {
                    if Instant::now() >= until { break None; }
                    match serde_json::from_str::<Value>(&line).map_err(|_| "malformed").and_then(|v| validate(v, &a)) {
                        Ok(c) => break Some(c), Err(e) => { reason = e; if e == "stale" { continue; } break None; }
                    }
                }, Err(mpsc::RecvTimeoutError::Timeout) => { reason = "deadline"; break None; },
                Err(mpsc::RecvTimeoutError::Disconnected) => { reason = "provider disconnected"; break None; }
            }
        };
        let elapsed = start.elapsed().as_millis(); let source = if cmd.is_some() { "terra" } else { "v2" };
        let cmd = cmd.unwrap_or_else(|| nav.decide_variant(&a, [4,1,10,3,0,6], p.turns-w.turn, 2));
        let sent = cmd.mice.clone(); w.step(&[Some(cmd)]);
        println!("{}", json!({"type":"applied","turn":a.turn_no,"source":source,"reason":if source=="v2" {Some(reason)} else {None},"wait_ms":elapsed,"commands":sent,"results":w.teams[t].last_moves})); io::stdout().flush().unwrap();
    }
}
#[cfg(test)] mod tests {
 use super::*;
 fn arena() -> Arena { serde_json::from_value(json!({"roundId":"r","turnNo":3,"mice":[{"id":"m","position":[0,0],"speed":2}],"cells":[[0,0],[1,0]],"walls":[]})).unwrap() }
 #[test] fn rejects_stale_and_invalid() { let a=arena(); assert!(validate(json!({"roundId":"r","turnNo":2,"mice":[{"id":"m","path":[]}]}),&a).is_err()); assert!(validate(json!({"roundId":"r","turnNo":3,"mice":[{"id":"m","path":[[2,0]]}]}),&a).is_err()); assert!(validate(json!({"roundId":"r","turnNo":3,"mice":[{"id":"x","path":[]}]}),&a).is_err()); assert!(validate(json!({"roundId":"r","turnNo":3,"mice":[{"id":"m","path":[[1,0]]}]}),&a).is_ok()); }
}
