use serde_json::Value;
use std::io::{self, Write};
use std::process::{Command, Stdio};

pub fn analyze(python: &str, model: &str, case: &Value) -> io::Result<Value> {
    let payload = serde_json::to_vec(case)?;
    let mut child = Command::new(python)
        .args(["-m", "game_bot.live_meta_worker", model])
        .env_remove("GAME_BOT_LIVE_TOKEN")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let written = child.stdin.take().unwrap().write_all(&payload);
    if let Err(error) = written {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let response = child.wait_with_output()?;
    if !response.status.success() {
        return Err(io::Error::other("Model worker failed."));
    }
    Ok(serde_json::from_slice(&response.stdout)?)
}
