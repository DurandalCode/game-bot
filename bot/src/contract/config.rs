use serde_json::{json, Map, Value};

pub struct HttpConfig {
    pub(crate) observe_path: String,
    pub(crate) observe_method: String,
    pub(crate) submit_method: String,
    pub(crate) submit_path: String,
    pub(crate) after_query: Option<String>,
    pub(crate) auth_header: String,
    pub(crate) auth_prefix: String,
    pub(crate) observation: Map<String, Value>,
    pub(crate) reply: Map<String, Value>,
    pub(crate) last: Map<String, Value>,
    pub(crate) command: Map<String, Value>,
    pub(crate) deadline_unit_ms: f64,
    pub(crate) observe_status: u16,
    pub(crate) accepted_status: u16,
    pub(crate) rejected_status: u16,
    pub(crate) rejection_reasons: Map<String, Value>,
    pub(crate) accepted_value: Value,
    pub(crate) action_json: bool,
}

fn header_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
}

fn path(value: &str) -> bool {
    value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('#')
        && !value.contains('\\')
        && value.bytes().all(|c| c.is_ascii_graphic())
}

fn overlay(
    target: &mut Map<String, Value>,
    values: &Map<String, Value>,
    group: &str,
) -> Result<(), String> {
    for (key, value) in values {
        let default = target
            .get_mut(key)
            .ok_or_else(|| format!("unknown API setting {group}{key}"))?;
        if let Some(object) = default.as_object_mut() {
            let value = value
                .as_object()
                .ok_or_else(|| format!("API setting {group}{key} must be an object"))?;
            if matches!(key.as_str(), "body" | "rejection_reasons") {
                *object = value.clone();
            } else {
                overlay(object, value, &format!("{group}{key}."))?;
            }
        } else {
            *default = value.clone();
        }
    }
    Ok(())
}

impl HttpConfig {
    pub fn from_file(path: Option<&std::path::Path>, official: bool) -> Result<Self, String> {
        let custom = match path {
            Some(path) => {
                let source = std::fs::read_to_string(path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                serde_json::from_str::<Value>(&source).map_err(|error| {
                    format!(
                        "{}: invalid JSON at line {}, column {}",
                        path.display(),
                        error.line(),
                        error.column()
                    )
                })?
            }
            None if official => {
                return Err("datsescape needs --api-file or GAME_BOT_API_FILE".into())
            }
            None => json!({}),
        };
        Self::from_value(&custom, official)
    }

    pub fn from_value(custom: &Value, official: bool) -> Result<Self, String> {
        let custom = custom
            .as_object()
            .ok_or("API contract must be a JSON object")?;
        if official
            && !["observe_path", "submit_path"]
                .iter()
                .all(|key| custom.contains_key(*key))
        {
            return Err("datsescape needs explicit observe_path and submit_path".into());
        }
        let mut defaults = json!({
            "observe_path": "/arena", "submit_path": "/move", "after_query": "after",
            "observe_method": "GET", "submit_method": "POST",
            "auth_header": "Authorization", "auth_prefix": "Bearer ",
            "observation": {
                "round": "/match_id", "tick": "/tick", "state": "/state", "remaining": "/remaining_ms",
                "last": "/last", "finished": "/finished", "eliminated": "/eliminated", "end_tick": null
            },
            "reply": {"accepted": "/accepted", "tick": "/tick", "error": "/error", "outcome": null, "errors": null},
            "last": {"tick": "/tick", "action": "/action", "outcome": "/outcome", "accepted": "/accepted"},
            "command": {"round": null, "tick": "tick", "action": "action", "body": {}, "flatten_action": false},
            "deadline_unit_ms": 1.0, "observe_status": 200, "accepted_status": 200, "rejected_status": 409,
            "rejection_reasons": {"duplicate": true, "late": false, "future": false, "illegal": false, "malformed": false},
            "accepted_value": true, "action_json": false
        });
        overlay(defaults.as_object_mut().unwrap(), custom, "")?;
        let text = |key| {
            defaults[key]
                .as_str()
                .ok_or_else(|| format!("API setting {key} must be a string"))
        };
        let observe_path = text("observe_path")?;
        let submit_path = text("submit_path")?;
        let observe_method = text("observe_method")?;
        let submit_method = text("submit_method")?;
        if !matches!(observe_method, "GET" | "POST")
            || !matches!(submit_method, "POST" | "PUT" | "PATCH")
        {
            return Err("unsupported HTTP method in API contract".into());
        }
        if !path(observe_path) || !path(submit_path) {
            return Err("API paths must start with / and belong to GAME_BOT_ARENA".into());
        }
        let after_query = if defaults["after_query"].is_null() {
            None
        } else {
            let name = text("after_query")?;
            if !header_name(name)
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            {
                return Err("API after_query must be a query parameter name or null".into());
            }
            Some(name.to_string())
        };
        let auth_header = text("auth_header")?;
        let auth_prefix = text("auth_prefix")?;
        if !header_name(auth_header) || auth_prefix.bytes().any(|c| c.is_ascii_control()) {
            return Err("invalid API auth_header or auth_prefix".into());
        }
        for group in ["observation", "reply", "last"] {
            for (key, value) in defaults[group].as_object().unwrap() {
                if !value.is_null()
                    && !value
                        .as_str()
                        .is_some_and(|s| s.is_empty() || s.starts_with('/'))
                {
                    return Err(format!(
                        "API setting {group}.{key} must be a JSON pointer or null"
                    ));
                }
            }
        }
        let command = defaults["command"].as_object().unwrap();
        let action = command["action"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or("API command.action must be a nonempty field name")?;
        if !command["tick"].is_null()
            && !command["tick"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s != action)
        {
            return Err("API command.tick must be a distinct field name or null".into());
        }
        if !command["round"].is_null()
            && !command["round"].as_str().is_some_and(|round| {
                !round.is_empty() && round != action && command["tick"].as_str() != Some(round)
            })
        {
            return Err("API command.round must be a distinct field name or null".into());
        }
        let flatten = command["flatten_action"]
            .as_bool()
            .ok_or("API command.flatten_action must be boolean")?;
        if flatten && defaults["action_json"] != true {
            return Err("API command.flatten_action requires action_json".into());
        }
        let status = |key| {
            defaults[key]
                .as_u64()
                .filter(|n| (100..=599).contains(n))
                .map(|n| n as u16)
                .ok_or_else(|| format!("API setting {key} must be an HTTP status"))
        };
        let deadline_unit_ms = defaults["deadline_unit_ms"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
            .ok_or("API deadline_unit_ms must be positive")?;
        let rejection_reasons = defaults["rejection_reasons"].as_object().unwrap();
        if !rejection_reasons.values().all(Value::is_boolean) {
            return Err("API rejection_reasons values must be booleans marking whether the turn was consumed".into());
        }
        Ok(Self {
            observe_path: observe_path.to_string(),
            observe_method: observe_method.to_string(),
            submit_method: submit_method.to_string(),
            submit_path: submit_path.to_string(),
            after_query,
            auth_header: auth_header.to_string(),
            auth_prefix: auth_prefix.to_string(),
            observation: defaults["observation"].as_object().unwrap().clone(),
            reply: defaults["reply"].as_object().unwrap().clone(),
            last: defaults["last"].as_object().unwrap().clone(),
            command: command.clone(),
            deadline_unit_ms,
            observe_status: status("observe_status")?,
            accepted_status: status("accepted_status")?,
            rejected_status: status("rejected_status")?,
            rejection_reasons: rejection_reasons.clone(),
            accepted_value: defaults["accepted_value"].clone(),
            action_json: defaults["action_json"]
                .as_bool()
                .ok_or("API action_json must be boolean")?,
        })
    }
}

pub(crate) fn field<'a>(value: &'a Value, fields: &Map<String, Value>, name: &str) -> &'a Value {
    fields
        .get(name)
        .and_then(Value::as_str)
        .and_then(|pointer| value.pointer(pointer))
        .unwrap_or(&Value::Null)
}
