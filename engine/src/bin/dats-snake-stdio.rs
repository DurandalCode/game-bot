//! Run Snake matches at logical ticks over stdin/stdout.

use std::io::{self, BufRead, Write};

use anyhow::{Context, Result};
use dats_engine::mechanic::{GameState, MatchConfig};
use dats_engine::policy::OneStep;
use dats_engine::snake::SnakeGame;
use indexmap::IndexMap;
use serde_json::{json, Value};

fn emit(output: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

fn play(
    config: &MatchConfig,
    lines: &mut impl Iterator<Item = io::Result<String>>,
    output: &mut impl Write,
) -> Result<()> {
    let candidate = config.participants.first().context("missing candidate")?;
    let mut game = SnakeGame::create(config)?;
    let policy = OneStep::default();
    let mut outcome = Value::Null;
    let mut last_actions = IndexMap::new();
    let fingerprint = game.fingerprint();
    while !game.finished() {
        game.activate_rules();
        game.mark_observed();
        emit(
            output,
            &json!({
                "tick": game.tick(), "state": game.observe(candidate), "outcome": outcome
            }),
        )?;
        let command = lines.next().context("expected candidate command")??;
        let command: Value = serde_json::from_str(&command)?;
        let mut actions = IndexMap::new();
        for name in &config.participants {
            let action = if !game.needs_command(name) {
                game.idle_command(name)
            } else if name == candidate {
                anyhow::ensure!(
                    game.validate_command(name, &command).is_ok(),
                    "illegal candidate command"
                );
                command.clone()
            } else {
                policy
                    .choose(&game.observe(name))
                    .map(|action| json!(action))
                    .unwrap_or_else(|| game.fallback_command(name, last_actions.get(name)))
            };
            if game.remembers(&action) {
                last_actions.insert(name.clone(), action.clone());
            }
            actions.insert(name.clone(), action);
        }
        outcome = game.resolve(&actions)?.outcomes[candidate].clone();
    }
    emit(
        output,
        &json!({
            "tick": game.tick(), "finished": true, "state": game.observe(candidate),
            "outcome": outcome, "fingerprint": fingerprint,
        }),
    )
}

fn main() -> Result<()> {
    let mut lines = io::stdin().lock().lines();
    let mut output = io::stdout().lock();
    while let Some(config) = lines.next() {
        play(&serde_json::from_str(&config?)?, &mut lines, &mut output)?;
    }
    Ok(())
}
