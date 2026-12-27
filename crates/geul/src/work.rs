//! No document may keep us busy for ever, and a document that brings us down must not take the
//! MCP server along: every call has a deadline, and calls from other programs run in a process
//! of their own.
use crate::actor::Actor;
use crate::files::SAVING;
use crate::registry::{self, Context};
use crate::{config, rpc};
use geul_core::{Code, Error, Result};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(60);

fn broken() -> Error {
    Error::new(Code::Failed, "이 문서를 다루다가 프로그램이 멈췄습니다. 저장한 것은 없습니다")
}

/// Run a feature on a thread of its own and stop waiting after a minute. The caller ends the
/// program afterwards, which also ends the thread.
pub fn within(ctx: Context, name: &str, params: Value) -> Result<Value> {
    let limit = std::env::var("GEUL_SECONDS").ok().and_then(|s| s.parse().ok()).map_or(LIMIT, Duration::from_secs);
    let (send, receive) = channel();
    let name = name.to_string();
    std::panic::set_hook(Box::new(|_| {})); // the answer says it; no trace with document text in it
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let _ = send.send(registry::call(&ctx, &name, &params));
        })
        .map_err(|e| Error::new(Code::Failed, e.to_string()))?;
    let mut answer = receive.recv_timeout(limit);
    if matches!(answer, Err(RecvTimeoutError::Timeout)) && SAVING.load(Ordering::SeqCst) {
        answer = receive.recv_timeout(LIMIT); // a finished document is on its way to the disk
    }
    match answer {
        Ok(a) => a,
        Err(RecvTimeoutError::Timeout) => Err(Error::new(Code::Timeout, "너무 오래 걸려 그만두었습니다")),
        Err(RecvTimeoutError::Disconnected) => Err(broken()),
    }
}

/// `geul worker`: one call from stdin, one answer on stdout. Only `apart` starts it.
pub fn worker() -> ExitCode {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    let call: Value = serde_json::from_str(&s).unwrap_or_default();
    let name = call["feature"].as_str().unwrap_or_default();
    let actor = Actor { kind: if call["kind"] == "mcp" { "mcp" } else { "external" }, name: call["name"].as_str().unwrap_or("unknown").into() };
    let answer = config::load(&config::path())
        .and_then(|rules| rpc::allowed(&rules, name).map(|()| rules))
        .and_then(|rules| within(Context { fence: rules.fence, actor }, name, call["params"].clone()));
    let line = match answer {
        Ok(v) => json!({"ok": v}),
        Err(e) => json!({"error": e}),
    };
    println!("{line}");
    ExitCode::SUCCESS
}

/// Run a call in its own process.
pub fn apart(name: &str, params: &Value, actor: &Actor) -> std::result::Result<Value, Value> {
    let fail = |e: Error| json!(e);
    let io = |e: std::io::Error| json!(Error::new(Code::Failed, e.to_string()));
    let me = std::env::current_exe().map_err(io)?;
    let mut child = Command::new(me).arg("worker").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(io)?;
    let call = json!({"feature": name, "params": params, "kind": actor.kind, "name": actor.name});
    // A worker that is gone already shows in its answer.
    let _ = child.stdin.take().expect("piped").write_all(call.to_string().as_bytes());
    let done = child.wait_with_output().map_err(io)?;
    match serde_json::from_slice::<Value>(&done.stdout) {
        Ok(mut v) if v.get("ok").is_some() => Ok(v["ok"].take()),
        Ok(mut v) if v.get("error").is_some() => Err(v["error"].take()),
        _ => Err(fail(broken())),
    }
}
