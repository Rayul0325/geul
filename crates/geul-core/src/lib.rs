//! geul core: reads a HWP 5.x / HWPX file into one model, finds the blanks a form wants filled,
//! writes a value into exactly the paragraph it belongs to, and refuses a copy that lost anything.
//!
//! No files, no network, no clock, no engine: bytes in, bytes out (`tests/border.rs` holds this).
pub mod blank;
pub mod check;
pub mod doc;
pub mod edit;
pub mod error;
pub mod fill;
pub mod hwp;
pub mod hwpx;
pub mod inflate;
pub mod inventory;
pub mod map;
pub mod record;
pub mod xml;
pub mod zip;

pub use doc::{Doc, Format};
pub use error::{Code, Error, Result};

/// sha256 as lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Read a document of either format.
pub fn read(bytes: &[u8]) -> Result<Doc> {
    if bytes.starts_with(b"PK\x03\x04") {
        hwpx::read(bytes)
    } else if bytes.starts_with(&hwp::CFB_SIGNATURE) {
        hwp::read(bytes)
    } else if bytes.starts_with(b"HWP Document File V3") {
        Err(Error::new(Code::Unsupported, "HWP 3.0 문서는 읽기만 할 수 있어 채우지 않습니다"))
    } else {
        Err(Error::new(Code::Unsupported, "한글 문서(.hwp, .hwpx)가 아닙니다"))
    }
}
