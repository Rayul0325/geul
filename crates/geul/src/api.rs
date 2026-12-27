//! `geul serve`: the local API. JSON-RPC 2.0, one message per line, on a socket in a folder that
//! only this account can open. Methods are the feature names: `blank.list`.
use crate::actor::Actor;
use crate::registry::{self, FEATURES};
use crate::rpc::{self, failure, refusal, success};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn default_socket() -> PathBuf {
    crate::config::home().join(".local/state/geul/run/geul.sock")
}

/// The whole surface as one document; pinned by a snapshot test.
pub fn document() -> Value {
    let methods: Vec<Value> =
        FEATURES.iter().map(|f| json!({"name": f.name, "summary": f.summary, "access": f.access.word(), "params": (f.params)()})).collect();
    json!({"api": "geul", "transport": "unix socket, JSON-RPC 2.0, one message per line", "methods": methods})
}

fn answer(m: &Value) -> Option<Value> {
    let (id, method) = (&m["id"], m["method"].as_str().unwrap_or_default());
    if registry::find(method).is_none() {
        return Some(failure(id, -32601, &format!("unknown method: {method}"), None));
    }
    Some(match rpc::run(method, &m["params"], Actor { kind: "external", name: "api".into() }) {
        Ok(v) => success(id, v),
        Err(e) => refusal(id, e),
    })
}

#[cfg(unix)]
pub fn run(socket: PathBuf) -> std::io::Result<()> {
    use std::io::{BufReader, Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let folder = socket.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "소켓에 폴더가 없습니다"))?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let meta = std::fs::metadata(folder)?;
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(Error::new(ErrorKind::PermissionDenied, format!("다른 계정도 열 수 있는 폴더입니다: {} (chmod 700)", folder.display())));
    }
    if let Ok(old) = std::fs::symlink_metadata(&socket) {
        use std::os::unix::fs::FileTypeExt;
        if !old.file_type().is_socket() || old.uid() != meta.uid() {
            return Err(Error::new(ErrorKind::AlreadyExists, "그 이름의 다른 파일이 있습니다"));
        }
        if UnixStream::connect(&socket).is_ok() {
            return Err(Error::new(ErrorKind::AddrInUse, "이미 켜져 있습니다"));
        }
        std::fs::remove_file(&socket)?; // left over from a program that has ended
    }
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    eprintln!("geul: {}", socket.display());
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if OPEN.fetch_add(1, Ordering::SeqCst) >= 16 {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            continue; // dropped: too many at once
        }
        std::thread::spawn(move || {
            if let Ok(input) = stream.try_clone() {
                let _ = rpc::serve(BufReader::new(input), &stream, answer);
            }
            OPEN.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn run(_: PathBuf) -> std::io::Result<()> {
    Err(std::io::Error::other("이 컴퓨터에서는 로컬 API를 쓸 수 없습니다"))
}
