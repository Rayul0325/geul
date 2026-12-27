//! What other programs may reach through MCP and the local API: `~/.config/geul/config.json`,
//! read again on every call.
//!   {"folders": ["~/Downloads"], "block": ["blank.fill"]}
//! No file = the defaults. A file that cannot be read = refuse everything.
use crate::files::Fence;
use geul_core::{Code, Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    folders: Option<Vec<String>>,
    #[serde(default)]
    block: Vec<String>,
}

pub struct Rules {
    pub fence: Fence,
    pub block: Vec<String>,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

pub fn path() -> PathBuf {
    std::env::var_os("GEUL_CONFIG").map_or_else(|| home().join(".config/geul/config.json"), PathBuf::from)
}

fn expand(folder: &str) -> PathBuf {
    match folder.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(folder),
    }
}

pub fn load(at: &Path) -> Result<Rules> {
    let bad = |e: String| Error::new(Code::Failed, format!("설정 파일을 읽지 못해 아무것도 하지 않습니다: {} ({e})", at.display()));
    let file = match std::fs::read(at) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| bad(e.to_string()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => File { folders: None, block: vec![] },
        Err(e) => return Err(bad(e.to_string())),
    };
    if let Some(b) = file.block.iter().find(|b| crate::registry::find(b).is_none()) {
        return Err(bad(format!("block에 없는 기능이 있습니다: {b}")));
    }
    let folders = file.folders.unwrap_or_else(|| ["~/Downloads", "~/Documents", "~/Desktop"].map(String::from).to_vec());
    // A folder that does not exist allows nothing.
    let real = folders.iter().filter_map(|f| std::fs::canonicalize(expand(f)).ok()).collect();
    Ok(Rules { fence: Fence(Some(real)), block: file.block })
}
