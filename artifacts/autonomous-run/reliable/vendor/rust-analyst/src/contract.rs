use serde_json::{json, Value};

fn allows_type(schema: &Value, name: &str) -> bool {
    schema["type"].as_str() == Some(name)
        || schema["type"].as_array().is_some_and(|types| types.iter().any(|kind| kind.as_str() == Some(name)))
}

fn permits(schema: &Value, value: &Value) -> bool {
    let correct_type = match value {
        Value::Null => allows_type(schema, "null")
            || (schema["nullable"].as_bool() == Some(true) && schema["type"].as_str().is_some()),
        Value::Bool(_) => allows_type(schema, "boolean"),
        Value::Number(number) => allows_type(schema, "number")
            || (allows_type(schema, "integer") && (number.is_i64() || number.is_u64())),
        Value::String(_) => allows_type(schema, "string"),
        _ => false,
    };
    correct_type
        && schema.get("enum").is_none_or(|options| options.as_array().is_some_and(|items| items.contains(value)))
        && schema.get("const").is_none_or(|required| required == value)
}

fn missing_fields(schema: &Value, body: Option<&Value>, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
    if path.len() >= 6 {
        return;
    }
    let Some(required) = schema["required"].as_array() else {
        return;
    };
    for key in required.iter().filter_map(Value::as_str) {
        let child = &schema["properties"][key];
        let value = body.and_then(|object| object.get(key));
        path.push(key.to_owned());
        if child["type"] == "object" && child["required"].as_array().is_some_and(|required| !required.is_empty())
            && value.is_none_or(Value::is_object)
        {
            missing_fields(child, value, path, found);
        } else if value.is_none() {
            found.push(path.clone());
        }
        path.pop();
    }
}

pub fn diagnose(input: &Value) -> Value {
    let no_repair = json!({"patch": null});
    let Some(path) = input["missing_path"].as_array() else {
        return no_repair;
    };
    let Some(keys): Option<Vec<_>> = path.iter().map(|key| key.as_str().map(str::to_owned)).collect() else {
        return no_repair;
    };
    let mut missing = Vec::new();
    missing_fields(&input["request_schema"], input.get("rejected_body"), &mut Vec::new(), &mut missing);
    if missing.as_slice() != [keys.clone()] {
        return no_repair;
    }

    let Some(field) = keys.iter().try_fold(&input["request_schema"], |node, key| {
        if !node["required"].as_array()?.iter().any(|name| name.as_str() == Some(key)) {
            return None;
        }
        node["properties"].get(key)
    }) else {
        return no_repair;
    };

    if field.get("default").is_some_and(|value| permits(field, value)) || permits(field, &Value::Null) {
        return json!({"patch": {"field_path": keys, "operation": "schema", "sources": [], "separator": null}});
    }
    if let Some(source) = field.get("x-value-from") {
        return json!({"patch": {"field_path": keys, "operation": "copy", "sources": [source], "separator": null}});
    }
    no_repair
}
