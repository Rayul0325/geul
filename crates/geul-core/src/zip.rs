//! Just enough ZIP: read through the central directory, and write the package again with every
//! untouched entry's compressed bytes copied as they are.
use crate::error::{Code, Error, Result};
use crate::inflate::{Budget, deflate};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    raw_name: Vec<u8>,
    made_by: u16,
    need: u16,
    flags: u16,
    method: u16,
    time: u16,
    date: u16,
    crc: u32,
    usize_: u32,
    extra: Vec<u8>,
    comment: Vec<u8>,
    int_attr: u16,
    ext_attr: u32,
    offset: usize,
    data: std::ops::Range<usize>,
}

/// Real documents hold a few hundred at most.
const MAX_ENTRIES: u16 = 10_000;

pub struct Archive<'a> {
    bytes: &'a [u8],
    /// In central-directory order.
    pub entries: Vec<Entry>,
    comment: Vec<u8>,
}

fn u16_at(b: &[u8], o: usize) -> Result<u16> {
    b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).ok_or_else(|| Error::broken("압축 목록이 잘렸습니다"))
}
fn u32_at(b: &[u8], o: usize) -> Result<u32> {
    b.get(o..o + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .ok_or_else(|| Error::broken("압축 목록이 잘렸습니다"))
}

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        let lowest = bytes.len().saturating_sub(22 + 0xffff);
        let end = (lowest..=bytes.len().saturating_sub(22))
            .rev()
            .find(|&i| bytes[i..].starts_with(b"PK\x05\x06"))
            .ok_or_else(|| Error::broken("압축 파일의 끝을 찾지 못했습니다"))?;
        let count = u16_at(bytes, end + 10)?;
        let cd = u32_at(bytes, end + 16)?;
        if count == 0xffff || cd == 0xffff_ffff {
            return Err(Error::new(Code::Unsupported, "아주 큰 압축 형식(zip64)의 문서는 다루지 않습니다"));
        }
        let comment_len = u16_at(bytes, end + 20)? as usize;
        let comment = bytes.get(end + 22..end + 22 + comment_len).unwrap_or_default().to_vec();
        if count > MAX_ENTRIES {
            return Err(Error::new(Code::TooLarge, "문서 묶음 속 파일이 너무 많습니다"));
        }
        let mut o = cd as usize;
        let mut names = std::collections::HashSet::new();
        let mut entries: Vec<Entry> = Vec::with_capacity(count as usize);
        for _ in 0..count {
            if u32_at(bytes, o)? != 0x0201_4b50 {
                return Err(Error::broken("압축 목록이 어긋났습니다"));
            }
            let (nl, xl, cl) =
                (u16_at(bytes, o + 28)? as usize, u16_at(bytes, o + 30)? as usize, u16_at(bytes, o + 32)? as usize);
            let tail = bytes.get(o + 46..o + 46 + nl + xl + cl).ok_or_else(|| Error::broken("압축 목록이 잘렸습니다"))?;
            let (csize, usize_) = (u32_at(bytes, o + 20)?, u32_at(bytes, o + 24)?);
            let offset = u32_at(bytes, o + 42)?;
            if csize == u32::MAX || usize_ == u32::MAX || offset == u32::MAX {
                return Err(Error::new(Code::Unsupported, "아주 큰 압축 형식(zip64)의 문서는 다루지 않습니다"));
            }
            let l = offset as usize;
            if u32_at(bytes, l)? != 0x0403_4b50 {
                return Err(Error::broken("압축 조각의 머리말이 어긋났습니다"));
            }
            let start = l + 30 + u16_at(bytes, l + 26)? as usize + u16_at(bytes, l + 28)? as usize;
            let data = start..start + csize as usize;
            if data.end > bytes.len() {
                return Err(Error::broken("압축 조각이 파일 밖으로 나갑니다"));
            }
            let raw_name = tail[..nl].to_vec();
            let name = String::from_utf8_lossy(&raw_name).into_owned();
            if !names.insert(raw_name.clone()) {
                return Err(Error::broken(format!("같은 이름의 조각이 둘입니다: {name}")));
            }
            entries.push(Entry {
                name,
                raw_name,
                made_by: u16_at(bytes, o + 4)?,
                need: u16_at(bytes, o + 6)?,
                flags: u16_at(bytes, o + 8)?,
                method: u16_at(bytes, o + 10)?,
                time: u16_at(bytes, o + 12)?,
                date: u16_at(bytes, o + 14)?,
                crc: u32_at(bytes, o + 16)?,
                usize_,
                extra: tail[nl..nl + xl].to_vec(),
                comment: tail[nl + xl..].to_vec(),
                int_attr: u16_at(bytes, o + 36)?,
                ext_attr: u32_at(bytes, o + 38)?,
                offset: l,
                data,
            });
            o += 46 + nl + xl + cl;
        }
        // Two names for one piece would let a small file unpack without end.
        let mut spans: Vec<(usize, usize)> = entries.iter().map(|e| (e.offset, e.data.end)).collect();
        spans.sort_unstable();
        if spans.windows(2).any(|w| w[1].0 < w[0].1) {
            return Err(Error::broken("압축 조각들이 서로 겹칩니다"));
        }
        Ok(Archive { bytes, entries, comment })
    }

    /// Everything about an entry except its contents and place, for the check.
    pub fn about(&self, e: &Entry) -> impl PartialEq + std::fmt::Debug {
        let e = e.clone();
        ((e.raw_name, e.made_by, e.need, e.flags & !8, e.method), (e.time, e.date, e.extra, e.comment, e.int_attr, e.ext_attr))
    }

    /// Names in the order the pieces stand in the file.
    pub fn order(&self) -> Vec<&str> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by_key(|e| e.offset);
        v.into_iter().map(|e| e.name.as_str()).collect()
    }

    pub fn comment(&self) -> &[u8] {
        &self.comment
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// The entry's stored bytes, still compressed.
    pub fn raw(&self, e: &Entry) -> &'a [u8] {
        &self.bytes[e.data.clone()]
    }

    pub fn read(&self, e: &Entry, budget: &mut Budget) -> Result<Vec<u8>> {
        if e.flags & 1 != 0 {
            return Err(Error::new(Code::Unsupported, "암호가 걸린 문서입니다"));
        }
        let out = match e.method {
            0 => {
                budget.take(e.data.len(), &e.name)?;
                self.raw(e).to_vec()
            }
            8 => budget.inflate(self.raw(e), &e.name)?.0,
            m => return Err(Error::broken(format!("모르는 압축 방식 {m}: {}", e.name))),
        };
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if crc.sum() != e.crc {
            return Err(Error::broken(format!("{}의 검사값이 맞지 않습니다", e.name)));
        }
        Ok(out)
    }

    /// The same package with some entries' contents replaced. Order, names, dates and the
    /// compressed bytes of all other entries stay.
    pub fn rewrite(&self, changed: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.bytes.len() + 1024);
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        order.sort_by_key(|&i| self.entries[i].offset);
        let mut placed = vec![(0u32, 0u32, 0u32, 0u32); self.entries.len()]; // offset, crc, csize, usize
        for i in order {
            let e = &self.entries[i];
            let fresh = changed.iter().find(|(n, _)| *n == e.name).map(|(_, body)| {
                let mut crc = flate2::Crc::new();
                crc.update(body);
                let packed = if e.method == 8 { deflate(body) } else { body.clone() };
                (packed, crc.sum(), body.len() as u32)
            });
            let (data, crc, usize_): (&[u8], u32, u32) = match &fresh {
                Some((d, c, u)) => (d, *c, *u),
                None => (self.raw(e), e.crc, e.usize_),
            };
            placed[i] = (u32::try_from(out.len()).map_err(|_| too_big())?, crc, data.len() as u32, usize_);
            out.extend(0x0403_4b50u32.to_le_bytes());
            for v in [e.need, e.flags & !8, e.method, e.time, e.date] {
                out.extend(v.to_le_bytes());
            }
            for v in [crc, data.len() as u32, usize_] {
                out.extend(v.to_le_bytes());
            }
            out.extend((e.raw_name.len() as u16).to_le_bytes());
            out.extend((e.extra.len() as u16).to_le_bytes());
            out.extend(&e.raw_name);
            out.extend(&e.extra);
            out.extend(data);
        }
        let cd = u32::try_from(out.len()).map_err(|_| too_big())?;
        for (e, (offset, crc, csize, usize_)) in self.entries.iter().zip(&placed) {
            out.extend(0x0201_4b50u32.to_le_bytes());
            for v in [e.made_by, e.need, e.flags & !8, e.method, e.time, e.date] {
                out.extend(v.to_le_bytes());
            }
            for v in [crc, csize, usize_] {
                out.extend(v.to_le_bytes());
            }
            for v in [e.raw_name.len() as u16, e.extra.len() as u16, e.comment.len() as u16, 0, e.int_attr] {
                out.extend(v.to_le_bytes());
            }
            out.extend(e.ext_attr.to_le_bytes());
            out.extend(offset.to_le_bytes());
            out.extend(&e.raw_name);
            out.extend(&e.extra);
            out.extend(&e.comment);
        }
        let cd_len = u32::try_from(out.len()).map_err(|_| too_big())? - cd;
        let n = self.entries.len() as u16;
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(n.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend(cd_len.to_le_bytes());
        out.extend(cd.to_le_bytes());
        out.extend((self.comment.len() as u16).to_le_bytes());
        out.extend(&self.comment);
        Ok(out)
    }
}

fn too_big() -> Error {
    Error::new(Code::TooLarge, "문서가 너무 큽니다")
}
