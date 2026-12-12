//! Run a full lobby of Rust policies against the Snake engine at logical ticks.

use std::io::{self, BufRead};

use anyhow::{ensure, Context, Result};
use dats_engine::geom::parse_point;
use dats_engine::mechanic::{GameState, MatchConfig};
use dats_engine::snake::SnakeGame;
use game_bot_rust_analyst::live::plan;
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Profile {
    mode: String,
    reward_weight: f64,
    collision_weight: f64,
    mobility_weight: f64,
    depth: u8,
    width: u8,
}

#[derive(Deserialize)]
struct LeagueMatch {
    config: MatchConfig,
    profiles: Vec<Profile>,
}

fn run(input: LeagueMatch) -> Result<Value> {
    let LeagueMatch { config, profiles } = input;
    ensure!(
        config.participants.len() == profiles.len(),
        "one policy per participant"
    );
    let mut game = SnakeGame::create(&config)?;
    let mut requests: Vec<_> = profiles
        .into_iter()
        .map(|p| {
            json!({
                "depth": p.depth, "width": p.width, "workers": 1, "budget_us": 45000,
                "strategy": {
                    "mode": p.mode, "reward_weight": p.reward_weight,
                    "collision_weight": p.collision_weight, "mobility_weight": p.mobility_weight,
                    "rule_estimates": [],
                },
            })
        })
        .collect();
    let mut previous = IndexMap::new();
    let mut budget_hits = 0;
    let mut fallbacks = 0;
    let mut turns_played = vec![0; requests.len()];
    let mut premium_picks = vec![0; requests.len()];
    let fingerprint = game.fingerprint();
    while !game.finished() {
        game.activate_rules();
        game.mark_observed();
        let mut actions = IndexMap::new();
        let mut premium_targets = vec![None; requests.len()];
        for (seat, name) in config.participants.iter().enumerate() {
            if !game.needs_command(name) {
                actions.insert(name.clone(), game.idle_command(name));
                continue;
            }

            turns_played[seat] += 1;
            let request = &mut requests[seat];
            request["state"] = game.observe_for_policy(name);
            let result = plan(request).context("planner rejected a live observation")?;
            budget_hits += u64::from(result["stop_reason"] == "time_budget");
            let action = if result["stop_reason"] != "no_path"
                && game.validate_command(name, &result["action"]).is_ok()
            {
                result["action"].clone()
            } else {
                fallbacks += 1;
                game.fallback_command(name, previous.get(name))
            };
            let state = &request["state"];
            let head = parse_point(&state["body"][0]).context("live head")?;
            let direction = action.as_str().context("move direction")?;
            let observed_wrap = state["public_rules"]["horizontal_wrap"]
                .as_bool()
                .unwrap_or(false);
            let target = dats_engine::geom::destination(
                head,
                dats_engine::geom::direction(direction).context("known direction")?,
                parse_point(&state["size"]).context("board size")?,
                observed_wrap,
            );
            if state["food"]
                .as_array()
                .context("food array")?
                .iter()
                .any(|food| food["kind"] == 5 && parse_point(&food["position"]) == Some(target))
            {
                premium_targets[seat] = Some(target);
            }
            if game.remembers(&action) {
                previous.insert(name.clone(), action.clone());
            }
            actions.insert(name.clone(), action);
        }

        let tick = game.resolve(&actions)?;
        for (seat, name) in config.participants.iter().enumerate() {
            let Some(target) = premium_targets[seat] else {
                continue;
            };
            let outcome = &tick.outcomes[name];
            if outcome["collision"] == false
                && outcome["respawned"] == false
                && parse_point(&outcome["head"]) == Some(target)
                && outcome["points_delta"] == outcome["reward"]
                && outcome["reward"].as_i64().is_some_and(|reward| reward > 0)
            {
                premium_picks[seat] += 1;
                requests[seat]["strategy"]["rule_estimates"] = json!([
                    {"rule": "premium_reward", "value": outcome["reward"]}
                ]);
            }
        }
    }

    let standings: Vec<_> = config
        .participants
        .iter()
        .enumerate()
        .map(|(seat, name)| {
            let snake = game.snake(name).expect("known participant");
            json!({
                "name": name, "points": snake.points, "collisions": snake.collisions,
                "turns_played": turns_played[seat], "premium_picks": premium_picks[seat],
            })
        })
        .collect();
    Ok(json!({
        "seed": config.seed, "turns": game.tick(), "fingerprint": fingerprint,
        "standings": standings, "budget_hits": budget_hits, "fallbacks": fallbacks,
    }))
}

fn main() -> Result<()> {
    for line in io::stdin().lock().lines() {
        println!("{}", run(serde_json::from_str(&line?)?)?);
    }
    Ok(())
}
