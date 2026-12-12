//! Durable state of one match in the data directory.
//!
//! Layout, next to the Python bot's files in `DATA/matches/`:
//! - `<id>.jsonl`            event journal, same event names and fields as the Python `Store.log`
//! - `<id>.revisions.jsonl`  versioned strategy revisions, appended under a compare-and-set
//! - `<id>.lock`             exclusive sender lock
//! - `<id>.control.json`     control endpoint (port, token, pid) of the running process
//! - `<id>.status.json`      last status and summary, readable after the process exits
//! - `<id>.report.md`        round report rebuilt from the journal

use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SECRET_FIELDS: [&str; 15] = [
    "authorization", "proxy-authorization", "headers", "api_key", "openai_api_key", "codex_api_key", "token",
    "team_token", "access_token", "refresh_token", "bearer_token", "x_api_key", "secret", "password",
    "control_token",
];

pub fn now_seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub struct Paths {
    pub dir: PathBuf,
    pub id: String,
}

impl Paths {
    pub fn new(data: &Path, id: &str) -> io::Result<Self> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "match id must use letters, digits, - or _"));
        }
        let dir = data.join("matches");
        fs::create_dir_all(&dir)?;
        Ok(Paths { dir, id: id.to_string() })
    }

    pub fn file(&self, suffix: &str) -> PathBuf {
        self.dir.join(format!("{}{suffix}", self.id))
    }
}

pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    {
        let mut file = File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_data()?;
    }
    fs::rename(&temporary, path)
}

/// Open for append. A line torn by an earlier crash is closed first, so the next record is not glued to it.
pub fn open_append(path: &Path) -> io::Result<File> {
    let mut file = OpenOptions::new().create(true).read(true).append(true).open(path)?;
    if file.metadata()?.len() > 0 {
        let mut last = [0u8];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            file.write_all(b"\n")?;
        }
    }
    Ok(file)
}

pub struct Journal {
    pub match_id: String,
    path: PathBuf,
    file: File,
    secrets: Vec<String>,
}

impl Journal {
    pub fn open(paths: &Paths, secrets: Vec<String>) -> io::Result<Self> {
        let path = paths.file(".jsonl");
        let file = open_append(&path)?;
        Ok(Journal { match_id: paths.id.clone(), path, file, secrets })
    }

    /// Append one event. `durable` forces it to disk before returning; used for send intents,
    /// round records and strategy revisions, which recovery relies on.
    pub fn log(&mut self, event: &str, fields: Value, durable: bool) -> io::Result<()> {
        let mut record = json!({"match_id": self.match_id, "event": event});
        if let (Value::Object(record), Value::Object(fields)) = (&mut record, fields) {
            record.extend(fields);
            record.insert("ts".into(), json!(now_seconds()));
        }
        let record = clean(record, &self.secrets);
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        if durable {
            self.file.sync_data()?;
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn clean(value: Value, secrets: &[String]) -> Value {
    match value {
        Value::Object(object) => Value::Object(object.into_iter().filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !SECRET_FIELDS.contains(&key.as_str()) && !SECRET_FIELDS.contains(&key.replace('-', "_").as_str())
        }).map(|(key, item)| (key, clean(item, secrets))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(|item| clean(item, secrets)).collect()),
        Value::String(mut text) => {
            for secret in secrets.iter().filter(|s| !s.is_empty()) {
                text = text.replace(secret.as_str(), "[redacted]");
            }
            Value::String(text)
        }
        other => other,
    }
}

pub fn read_events(path: &Path) -> io::Result<Vec<Value>> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let mut events = Vec::new();
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        // A torn last line after a crash is ignored; everything before it is intact.
        if let Ok(value) = serde_json::from_str::<Value>(&line) {
            events.push(value);
        }
    }
    Ok(events)
}

pub fn tail_events(path: &Path, limit: usize) -> io::Result<Vec<Value>> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let mut window = VecDeque::with_capacity(limit + 1);
    for line in BufReader::new(File::open(path)?).lines() {
        window.push_back(line?);
        if window.len() > limit {
            window.pop_front();
        }
    }
    Ok(window.into_iter().filter_map(|line| serde_json::from_str(&line).ok()).collect())
}

#[derive(Clone, Debug)]
pub struct Revision {
    pub number: u64,
    pub strategy: Value,
}

pub struct Revisions {
    path: PathBuf,
    rows: Vec<Value>,
}

impl Revisions {
    pub fn open(paths: &Paths, initial: &Value) -> io::Result<Self> {
        let path = paths.file(".revisions.jsonl");
        let rows: Vec<Value> = read_events(&path)?.into_iter().enumerate()
            .take_while(|(index, row)| row["revision"].as_u64() == Some(*index as u64 + 1))
            .map(|(_, row)| row).collect();
        let mut revisions = Revisions { path, rows };
        if revisions.rows.is_empty() {
            revisions.append(json!({
                "revision": 1, "strategy": initial, "source": "initial", "reason": "Starting strategy",
                "parent_revision": null,
            }))?;
        }
        Ok(revisions)
    }

    fn append(&mut self, row: Value) -> io::Result<()> {
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        let mut line = serde_json::to_vec(&row)?;
        line.push(b'\n');
        file.write_all(&line)?;
        file.sync_data()?;
        self.rows.push(row);
        Ok(())
    }

    pub fn current(&self) -> Revision {
        let row = self.rows.last().expect("revision 1 exists");
        Revision { number: row["revision"].as_u64().unwrap(), strategy: row["strategy"].clone() }
    }

    pub fn get(&self, number: u64) -> Option<Revision> {
        let row = self.rows.get(number.checked_sub(1)? as usize)?;
        Some(Revision { number, strategy: row["strategy"].clone() })
    }

    /// Compare-and-set: store `strategy` as the next revision only if `expected` is still current.
    pub fn replace(&mut self, expected: u64, strategy: Value, source: &str, reason: &str) -> io::Result<Option<Revision>> {
        if self.current().number != expected {
            return Ok(None);
        }
        let number = expected + 1;
        self.append(json!({
            "revision": number, "strategy": strategy, "source": source, "reason": reason,
            "parent_revision": expected,
        }))?;
        Ok(Some(Revision { number, strategy }))
    }

    pub fn history(&self, limit: usize) -> Vec<Value> {
        self.rows.iter().rev().take(limit).map(|row| json!({
            "revision": row["revision"], "strategy": row["strategy"], "source": row["source"], "reason": row["reason"],
        })).collect()
    }
}

/// What the journal says about earlier runs of the same match.
#[derive(Default, Debug)]
pub struct Replay {
    /// Highest tick per round for which a command was sent or may have been sent.
    pub highest_sent: BTreeMap<String, i64>,
    /// Sends with no recorded server answer, as (round, tick, action).
    pub unconfirmed: Vec<(String, i64, String)>,
    pub finished_rounds: Vec<Value>,
    pub events: usize,
    pub sends: usize,
    pub accepted: usize,
}

pub fn replay(events: &[Value]) -> Replay {
    let mut replay = Replay { events: events.len(), ..Replay::default() };
    let mut open: BTreeMap<(String, i64), String> = BTreeMap::new();
    for event in events {
        let round = event["round_id"].as_str().unwrap_or("").to_string();
        let tick = event["tick"].as_i64();
        match event["event"].as_str() {
            Some("send") => {
                if let Some(tick) = tick {
                    replay.sends += 1;
                    let entry = replay.highest_sent.entry(round.clone()).or_insert(tick);
                    *entry = (*entry).max(tick);
                    open.insert((round, tick), event["action"].as_str().unwrap_or("").to_string());
                }
            }
            Some("turn") | Some("reconciled") => {
                if let Some(tick) = tick {
                    if event["submission"] == "accepted" || event["submission"] == "confirmed"
                        || event["result"] == "accepted" {
                        replay.accepted += 1;
                    }
                    if event["event"] == "turn" && event["submission"] != "unconfirmed" || event["event"] == "reconciled" {
                        open.remove(&(round, tick));
                    }
                }
            }
            Some("round_finished") => replay.finished_rounds.push(event.clone()),
            _ => {}
        }
    }
    replay.unconfirmed = open.into_iter().map(|((round, tick), action)| (round, tick, action)).collect();
    replay
}

pub fn build_report(paths: &Paths, rounds: &[Value]) -> io::Result<()> {
    let mut seen = std::collections::HashSet::new();
    let mut text = String::from("# Отчёт Rust-бота\n\n");
    for row in rounds {
        let round = row["round_id"].as_str().unwrap_or("");
        if !seen.insert(round.to_string()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("duplicate round {round} in journal")));
        }
        text.push_str(&format!(
            "- {round}: {} очков, принято ходов {}, отправок {}\n",
            row["points"], row["accepted"], row["sends"],
        ));
    }
    write_atomic(&paths.file(".report.md"), &text)
}
