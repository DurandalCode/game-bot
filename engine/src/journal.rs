//! Gzip JSONL journals.
//!
//! `match.jsonl.gz` keeps the event names and fields of
//! `game_bot.live_match.LiveMatch`, so `game_bot.live_report.summarize` and
//! the existing analysis read it unchanged. `arbiter.jsonl.gz` is the
//! arbiter-only log: full schedule (hidden changes included), activations,
//! spawns and per-tick world hashes. Player observations never contain it.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{Map, Value};

pub struct Journal {
    pub path: PathBuf,
    out: BufWriter<GzEncoder<File>>,
}

impl Journal {
    pub fn create(path: &Path) -> Result<Self> {
        let file = File::create(path)?;
        Ok(Journal {
            path: path.to_path_buf(),
            out: BufWriter::with_capacity(1 << 20, GzEncoder::new(file, Compression::new(1))),
        })
    }

    pub fn event(&mut self, name: &str, fields: Map<String, Value>) -> Result<()> {
        let mut row = Map::with_capacity(fields.len() + 1);
        row.insert("event".into(), Value::String(name.into()));
        row.extend(fields);
        serde_json::to_writer(&mut self.out, &Value::Object(row))?;
        self.out.write_all(b"\n")?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }

    /// Flush and write the gzip trailer without consuming the journal.
    pub fn close(&mut self) -> Result<()> {
        self.out.flush()?;
        self.out.get_mut().try_finish()?;
        self.out.get_ref().get_ref().sync_all()?;
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        let gz = self.out.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?;
        gz.finish()?.sync_all()?;
        Ok(())
    }
}

/// Read a `.jsonl` or `.jsonl.gz` file line by line.
pub fn read_lines(path: &Path) -> Result<Box<dyn Iterator<Item = Result<Value>>>> {
    let file = File::open(path)?;
    let reader: Box<dyn BufRead> = if path.extension().is_some_and(|e| e == "gz") {
        Box::new(BufReader::new(MultiGzDecoder::new(file)))
    } else {
        Box::new(BufReader::new(file))
    };
    Ok(Box::new(
        reader
            .lines()
            .filter(|l| l.as_ref().map(|s| !s.trim().is_empty()).unwrap_or(true))
            .map(|line| -> Result<Value> { Ok(serde_json::from_str(&line?)?) }),
    ))
}

#[macro_export]
macro_rules! fields {
    ($($key:expr => $value:expr),* $(,)?) => {{
        let mut m = serde_json::Map::new();
        $( m.insert($key.to_string(), serde_json::json!($value)); )*
        m
    }};
}
