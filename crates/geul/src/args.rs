//! `geul blank list 파일 --table 2` → parameters, by the feature's own schema.
use crate::registry::Feature;
use geul_core::{Code, Error, Result};
use serde_json::{Map, Value};

pub fn params(f: &Feature, words: &[&str]) -> Result<Value> {
    let bad = |m: String| Error::new(Code::BadParams, m);
    let schema = (f.params)();
    let mut out = Map::new();
    let mut free = f.positional.iter();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        i += 1;
        let (name, given) = match w.strip_prefix("--") {
            Some(n) => match n.split_once('=') {
                Some((n, v)) => (n.replace('-', "_"), Some(v.to_string())),
                None => (n.replace('-', "_"), None),
            },
            None => match free.next() {
                Some(n) => (n.to_string(), Some(w.to_string())),
                None => return Err(bad(format!("남는 값이 있습니다: {w}"))),
            },
        };
        let kind = schema["properties"][&name]["type"].as_str().ok_or_else(|| bad(format!("모르는 이름입니다: --{name}")))?;
        let value = match (kind, given) {
            ("boolean", None) => Value::Bool(true),
            (_, None) => {
                i += 1;
                read(kind, words.get(i - 1).ok_or_else(|| bad(format!("--{name} 뒤에 값이 필요합니다")))?)?
            }
            (_, Some(v)) => read(kind, &v)?,
        };
        if out.insert(name.clone(), value).is_some() {
            return Err(bad(format!("--{name}을(를) 두 번 주었습니다")));
        }
    }
    Ok(Value::Object(out))
}

fn read(kind: &str, v: &str) -> Result<Value> {
    if kind == "string" {
        return Ok(v.into());
    }
    // `@값.json` reads a file, so that private values do not stay in the shell history
    let text = match v.strip_prefix('@') {
        Some(f) => std::fs::read_to_string(f).map_err(|e| Error::new(Code::NotFound, format!("{f}를 읽지 못했습니다 ({e})")))?,
        None => v.to_string(),
    };
    serde_json::from_str(&text).map_err(|e| Error::new(Code::BadParams, format!("JSON이 아닙니다: {v} ({e})")))
}

pub fn synopsis(f: &Feature) -> String {
    let schema = (f.params)();
    let mut s = f.name.replace('.', " ");
    for p in f.positional {
        s += &format!(" <{p}>");
    }
    for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !f.positional.contains(&r) {
            s += &format!(" --{r} …");
        }
    }
    s
}

pub fn usage(f: &Feature) -> String {
    let schema = (f.params)();
    let mut s = format!("geul {}\n{}\n\n", synopsis(f), f.summary);
    for (k, v) in schema["properties"].as_object().expect("an object") {
        s += &format!("  --{:<14}{}\n", k, v["description"].as_str().unwrap_or(match k.as_str() {
            "values" => "[{\"id\":\"b1\",\"label\":\"성명\",\"value\":\"…\"}] 또는 @값.json",
            _ => "",
        }));
    }
    s
}
