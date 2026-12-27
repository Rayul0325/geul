//! Raw deflate with a cap per stream and a budget per file.
use crate::error::{Code, Error, Result};
use std::io::{Read, Write};

pub const PER_STREAM: usize = 256 << 20;
pub const TOTAL: usize = 512 << 20;

pub struct Budget {
    per_stream: usize,
    left: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { per_stream: PER_STREAM, left: TOTAL }
    }
}

impl Budget {
    pub fn new(per_stream: usize, total: usize) -> Self {
        Budget { per_stream, left: total }
    }
    fn too_large(what: &str) -> Error {
        Error::new(Code::TooLarge, format!("압축을 풀면 너무 큽니다: {what}"))
    }
    /// Reserve bytes that are stored without compression.
    pub fn take(&mut self, n: usize, what: &str) -> Result<()> {
        if n > self.per_stream || n > self.left {
            return Err(Self::too_large(what));
        }
        self.left -= n;
        Ok(())
    }
    /// The unpacked bytes, and how many packed bytes they took.
    pub fn inflate(&mut self, data: &[u8], what: &str) -> Result<(Vec<u8>, usize)> {
        let cap = self.per_stream.min(self.left);
        let mut out = Vec::new();
        let mut from = flate2::bufread::DeflateDecoder::new(data);
        from.by_ref()
            .take(cap as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| Error::broken(format!("{what} 압축 풀기 실패 ({e})")))?;
        if out.len() > cap {
            return Err(Self::too_large(what));
        }
        self.left -= out.len();
        let used = from.total_in() as usize;
        Ok((out, used))
    }
}

/// CRC-32 and length, little endian: what 한글 puts behind a packed section.
pub fn seal(data: &[u8]) -> [u8; 8] {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    let mut out = [0; 8];
    out[..4].copy_from_slice(&crc.sum().to_le_bytes());
    out[4..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).expect("writing to memory");
    e.finish().expect("writing to memory")
}
