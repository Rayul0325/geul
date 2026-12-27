//! JSON-RPC 2.0, one message per line: the shared part of MCP (stdio) and the local API (socket).
use crate::actor::Actor;
use crate::config::Rules;
use crate::work;
use geul_core::{Code, Error};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};

const MAX_LINE: u64 = 16 << 20;

/// Answer lines until the other side closes. `answer` returns `None` for notifications.
pub fn serve(mut input: impl BufRead, mut output: impl Write, mut answer: impl FnMut(&Value) -> Option<Value>) -> std::io::Result<()> {
    loop {
        let mut line = Vec::new();
        if input.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.last() != Some(&b'\n') && line.len() as u64 >= MAX_LINE {
            writeln!(output, "{}", failure(&Value::Null, -32600, "message is too long", None))?;
            return output.flush(); // the rest of the line cannot be told from a new message
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let reply = match serde_json::from_slice::<Value>(&line) {
            Err(e) => Some(failure(&Value::Null, -32700, &format!("not JSON: {e}"), None)),
            Ok(m) if m["jsonrpc"] != "2.0" || !m["method"].is_string() || !(m["id"].is_null() || m["id"].is_string() || m["id"].is_number()) => {
                // A reply to something we never asked is not a request.
                (m.get("result").is_none() && m.get("error").is_none()).then(|| failure(&Value::Null, -32600, "not a JSON-RPC 2.0 request", None))
            }
            Ok(m) if m.get("id").is_none() => {
                answer(&m);
                None
            }
            Ok(m) => answer(&m),
        };
        if let Some(r) = reply {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
}

pub fn success(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub fn failure(id: &Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut e = json!({"code": code, "message": message});
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": e})
}

/// Our own errors travel in `error.data`; the integer is always -32000.
pub fn refusal(id: &Value, e: Value) -> Value {
    let code = e["code"].as_str().unwrap_or("E_FAILED").to_string();
    failure(id, -32000, &code, Some(e))
}

/// Blocked by the person's own settings?
pub fn allowed(rules: &Rules, name: &str) -> Result<(), Error> {
    if rules.block.iter().any(|b| b == name) {
        return Err(Error::new(Code::Unsupported, format!("설정에서 막아 둔 기능입니다: {name}")));
    }
    Ok(())
}

/// Run a feature for another program: inside the allowed folders, unless blocked, and recorded.
/// The error is the JSON form of `geul_core::Error`.
pub fn run(name: &str, params: &Value, actor: Actor) -> Result<Value, Value> {
    let empty = json!({});
    work::apart(name, if params.is_null() { &empty } else { params }, &actor)
}
