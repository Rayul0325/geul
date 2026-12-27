//! Who made which file: one line per new file in `~/.local/state/geul/log.jsonl`.
//! It holds paths and hashes, never what was written into the document.
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Actor {
    /// cli | mcp | external
    pub kind: &'static str,
    /// What the caller calls itself: a label, not a proof.
    pub name: String,
}

fn log_path() -> PathBuf {
    std::env::var_os("GEUL_LOG").map_or_else(|| crate::config::home().join(".local/state/geul/log.jsonl"), PathBuf::from)
}

pub fn record(actor: &Actor, feature: &str, from: &str, saved: &str, sha256: &str) -> std::io::Result<()> {
    let at = log_path();
    if let Some(d) = at.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = plain(&actor.name);
    let line = json!({"at": now_utc(), "actor": {"kind": actor.kind, "name": name}, "feature": feature, "from": from, "saved": saved, "sha256": sha256});
    let mut open = std::fs::OpenOptions::new();
    open.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    // one write call, so lines of two programs do not mix
    open.open(at)?.write_all(format!("{line}\n").as_bytes())
}

/// A name as a short line of text, whatever the caller sent.
pub fn plain(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn now() -> std::time::Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

/// `2026-12-25T13:50:12Z`
pub fn now_utc() -> String {
    utc(now().as_secs())
}

fn utc(seconds: u64) -> String {
    let (days, s) = (seconds / 86_400, seconds % 86_400);
    // civil-from-days (Howard Hinnant), for dates after 1970
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as u64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// One id per call: no two calls of this account get the same.
pub fn request_id(seed: &str) -> String {
    let t = now();
    let hash = geul_core::sha256_hex(format!("{seed} {} {}", t.as_nanos(), std::process::id()).as_bytes());
    format!("r{}-{}", utc(t.as_secs()).replace(['-', ':', 'T', 'Z'], ""), &hash[..8])
}

#[cfg(test)]
#[test]
fn utc_is_a_calendar() {
    for (s, want) in [(0, "1970-01-01T00:00:00Z"), (951_782_400, "2000-02-29T00:00:00Z"), (1_798_206_612, "2026-12-25T13:50:12Z"), (4_102_444_799, "2099-12-31T23:59:59Z")] {
        assert_eq!(utc(s), want);
    }
}
