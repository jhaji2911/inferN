//! Checks a model's JSON reply against a small subset of JSON Schema.

use serde_json::Value;

/// Check `value` against the supported schema keywords. Returns every problem.
pub fn schema_errors(schema: &Value, value: &Value) -> Vec<String> {
    fn walk(schema: &Value, value: &Value, path: &str, out: &mut Vec<String>) {
        let here = if path.is_empty() { "the reply".to_string() } else { path.to_string() };
        if let Some(kind) = schema.get("type").and_then(Value::as_str) {
            let ok = match kind {
                "string" => value.is_string(),
                "number" => value.is_number(),
                "integer" => value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0),
                "boolean" => value.is_boolean(),
                "array" => value.is_array(),
                "object" => value.is_object(),
                "null" => value.is_null(),
                _ => true,
            };
            if !ok {
                out.push(format!("{here} must be {kind}"));
                return;
            }
        }
        if let Some(options) = schema.get("enum").and_then(Value::as_array) {
            if !options.contains(value) {
                out.push(format!("{here} must be one of {}", options.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(", ")));
            }
        }
        if let (Some(text), Some(max)) = (value.as_str(), schema.get("maxLength").and_then(Value::as_u64)) {
            if text.chars().count() as u64 > max {
                out.push(format!("{here} is longer than {max} characters"));
            }
        }
        if let (Some(text), Some(min)) = (value.as_str(), schema.get("minLength").and_then(Value::as_u64)) {
            if (text.chars().count() as u64) < min {
                out.push(format!("{here} is shorter than {min} characters"));
            }
        }
        if let Some(n) = value.as_f64() {
            if schema.get("minimum").and_then(Value::as_f64).is_some_and(|min| n < min) {
                out.push(format!("{here} is below the minimum"));
            }
            if schema.get("maximum").and_then(Value::as_f64).is_some_and(|max| n > max) {
                out.push(format!("{here} is above the maximum"));
            }
        }
        if let Some(items) = value.as_array() {
            if schema.get("maxItems").and_then(Value::as_u64).is_some_and(|max| items.len() as u64 > max) {
                out.push(format!("{here} has too many items"));
            }
            if schema.get("minItems").and_then(Value::as_u64).is_some_and(|min| (items.len() as u64) < min) {
                out.push(format!("{here} has too few items"));
            }
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    walk(item_schema, item, &format!("{path}[{index}]"), out);
                }
            }
        }
        if let Some(map) = value.as_object() {
            let properties = schema.get("properties").and_then(Value::as_object);
            for required in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !map.contains_key(required) {
                    out.push(format!("{here} is missing “{required}”"));
                }
            }
            for (key, item) in map {
                match properties.and_then(|p| p.get(key)) {
                    Some(sub) => walk(sub, item, &if path.is_empty() { key.clone() } else { format!("{path}.{key}") }, out),
                    None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => out.push(format!("{here} has an unexpected field “{key}”")),
                    None => {}
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(schema, value, "", &mut out);
    out
}

/// Parse a model reply as a JSON object, tolerating fences and surrounding prose.
pub fn parse_json(text: &str) -> Result<Value, String> {
    let trimmed = text.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    serde_json::from_str(trimmed).or_else(|first| {
        let (start, end) = (trimmed.find('{'), trimmed.rfind('}'));
        match (start, end) {
            (Some(s), Some(e)) if e > s => serde_json::from_str(&trimmed[s..=e]).map_err(|e| e.to_string()),
            _ => Err(first.to_string()),
        }
    })
}
