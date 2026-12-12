//! Independent one-turn counterfactuals from Surveyor observations.
//! Only the proposed dashes are executed. All other mice wait.
use escape_bench::{
    api::{Arena, Command},
    engine::TeamCmd,
    hunt::engage,
    params::Params,
    shadow::{world_from, Memory},
};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufRead, BufReader},
};
fn main() {
    let p = Params {
        squad_size: 5,
        ..Default::default()
    };
    let file = std::env::args().nth(1).expect("path to the match journal");
    let mut frames = 0;
    let mut live = 0;
    let mut seen = 0;
    let mut opportunities = 0;
    let mut dashes = 0;
    let mut hits = 0;
    let mut lethal = 0;
    let mut kills = 0;
    let mut invalid = 0;
    let mut solo = 0;
    let mut closing = 0;
    let mut mem = Memory::default();
    for line in BufReader::new(File::open(file).unwrap()).lines() {
        let mut v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if v["event"] != "turn" {
            continue;
        }
        let a: Arena = serde_json::from_value(v["observation"].take()).unwrap();
        frames += 1;
        mem.absorb(&a);
        if a.mice.is_empty() {
            continue;
        }
        live += 1;
        if a.enemy.is_empty() {
            continue;
        }
        seen += 1;
        let mut c = TeamCmd::default();
        engage(&a, &mut c, false);
        if c.mice.is_empty() {
            continue;
        }
        opportunities += 1;
        let mut fin = TeamCmd::default();
        engage(&a, &mut fin, true);
        solo += usize::from(!fin.mice.is_empty());
        dashes += c.mice.len();
        let mut w = world_from(&a, &mem, &p);
        let (reply, cmd) = w.submit(
            0,
            &Command {
                mice: c.mice,
                ..Default::default()
            },
        );
        assert!(reply.errors.is_empty(), "{reply:?}");
        w.step(&[cmd]);
        invalid += w.teams[0]
            .last_moves
            .iter()
            .filter(|r| r.reason == "invalid")
            .count();
        hits += w
            .events
            .iter()
            .filter(|ev| ev.kind == "hit" && ev.team == 0 && ev.value > 0)
            .count();
        lethal += usize::from(w.teams[0].kills > 0);
        closing += usize::from(w.teams[0].kills > 0 && v["submission"] == "accepted");
        kills += w.teams[0].kills;
    }
    println!(
        "{}",
        json!({"frames":frames,"live":live,"seen":seen,"attack_frames":opportunities,"dashes":dashes,"damage_hits":hits,"solo_finish_frames":solo,"kill_frames":lethal,"kill_frames_on_accepted_turns":closing,"kills":kills,"invalid":invalid})
    );
}
