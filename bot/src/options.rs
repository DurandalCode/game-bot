use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

/// Read literal assignments. The configuration file never executes shell code.
pub(crate) fn load_env(path: &Path, required: bool) -> Result<BTreeMap<String, String>, String> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if !required && error.kind() == io::ErrorKind::NotFound => {
            return Ok(BTreeMap::new())
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut values = BTreeMap::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let invalid = || format!("{}:{}: expected NAME=value", path.display(), index + 1);
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (key, value) = line.split_once('=').ok_or_else(invalid)?;
        let key = key.trim();
        if !key
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(invalid());
        }
        let value = value.trim();
        let value = match value.as_bytes().first() {
            Some(quote @ (b'\'' | b'"')) => {
                let end = value.len() - 1;
                if end == 0 || value.as_bytes()[end] != *quote {
                    return Err(invalid());
                }
                &value[1..end]
            }
            _ => value
                .split_once(" #")
                .map_or(value, |(value, _)| value.trim_end()),
        };
        values.insert(key.to_owned(), value.to_owned());
    }
    Ok(values)
}

pub(crate) fn setting(file: &BTreeMap<String, String>, key: &str) -> Option<String> {
    std::env::var(key).ok().or_else(|| file.get(key).cloned())
}
