//! Checks values against the small part of JSON Schema that the registry uses.
use serde_json::Value;

pub fn check(schema: &Value, value: &Value, at: &str, out: &mut Vec<String>) {
    let name = if at.is_empty() { "값" } else { at };
    let kind = schema["type"].as_str().unwrap_or("");
    let ok = match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_u64() || value.is_i64(),
        _ => true,
    };
    if !ok {
        let ko = match kind {
            "object" => "묶음({})",
            "array" => "목록([])",
            "string" => "글",
            "boolean" => "true나 false",
            _ => "정수",
        };
        out.push(format!("{name}: {ko}이어야 합니다"));
        return;
    }
    if let Some(min) = schema["minimum"].as_i64()
        && value.as_i64().is_some_and(|v| v < min)
    {
        out.push(format!("{name}: {min} 이상이어야 합니다"));
    }
    if schema["minLength"].as_u64().is_some_and(|n| value.as_str().is_some_and(|s| (s.chars().count() as u64) < n)) {
        out.push(format!("{name}: 비어 있습니다"));
    }
    if schema["minItems"].as_u64().is_some_and(|n| value.as_array().is_some_and(|s| (s.len() as u64) < n)) {
        out.push(format!("{name}: 비어 있습니다"));
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        out.push(format!("{name}: 쓸 수 있는 값은 {}입니다", Value::from(allowed.clone())));
    }
    if let Some(items) = value.as_array() {
        for (i, v) in items.iter().enumerate() {
            check(&schema["items"], v, &format!("{at}[{i}]"), out);
        }
    }
    if let (Some(map), Some(known)) = (value.as_object(), schema["properties"].as_object()) {
        let path = |k: &str| if at.is_empty() { k.to_string() } else { format!("{at}.{k}") };
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !map.contains_key(r) {
                out.push(format!("{}: 꼭 있어야 합니다", path(r)));
            }
        }
        for (k, v) in map {
            match known.get(k) {
                Some(s) => check(s, v, &path(k), out),
                None => out.push(format!("{}: 모르는 값입니다", path(k))),
            }
        }
    }
}
