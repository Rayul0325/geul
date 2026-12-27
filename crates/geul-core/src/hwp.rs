//! Reads HWP 5.x (compound file, records) into the model.
use crate::doc::*;
use crate::error::{Code, Error, Result};
use crate::inflate::Budget;
use std::io::{Cursor, Read};
use std::ops::Range;

pub const CFB_SIGNATURE: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

pub mod tag {
    const B: u16 = 0x10;
    pub const FACE_NAME: u16 = B + 3;
    pub const BIN_DATA: u16 = B + 2;
    pub const BORDER_FILL: u16 = B + 4;
    pub const CHAR_SHAPE: u16 = B + 5;
    pub const PARA_HEADER: u16 = B + 50;
    pub const PARA_TEXT: u16 = B + 51;
    pub const PARA_CHAR_SHAPE: u16 = B + 52;
    pub const PARA_LINE_SEG: u16 = B + 53;
    pub const PARA_RANGE_TAG: u16 = B + 54;
    pub const CTRL_HEADER: u16 = B + 55;
    pub const LIST_HEADER: u16 = B + 56;
    pub const SHAPE_COMPONENT: u16 = B + 60;
    pub const TABLE: u16 = B + 61;
    pub const CTRL_DATA: u16 = B + 71;
    pub const EQEDIT: u16 = B + 72;
    pub const TEXTART: u16 = B + 74;
    pub const CHART_DATA: u16 = B + 79;
    pub const VIDEO_DATA: u16 = B + 82;
}

/// One record: `raw` covers its header too.
#[derive(Debug, Clone)]
pub struct Rec {
    pub tag: u16,
    pub level: u16,
    pub raw: Range<usize>,
    pub data: Range<usize>,
}

pub fn records(stream: &[u8]) -> Result<Vec<Rec>> {
    let word = |o: usize| -> Result<u32> {
        stream
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| Error::broken("기록이 중간에 끝났습니다"))
    };
    let mut out = Vec::new();
    let mut o = 0;
    while o + 4 <= stream.len() {
        let start = o;
        let h = word(o)?;
        o += 4;
        let mut size = (h >> 20) as usize;
        if size == 0xfff {
            size = word(o)? as usize;
            o += 4;
        }
        if size > stream.len() - o {
            return Err(Error::broken("기록이 중간에 끝났습니다"));
        }
        out.push(Rec { tag: (h & 0x3ff) as u16, level: (h >> 10 & 0x3ff) as u16, raw: start..o + size, data: o..o + size });
        o += size;
    }
    if o != stream.len() {
        return Err(Error::broken("기록 뒤에 남는 바이트가 있습니다"));
    }
    Ok(out)
}

pub fn record_bytes(tag: u16, level: u16, data: &[u8]) -> Vec<u8> {
    let head = tag as u32 | (level as u32) << 10;
    let mut out = Vec::with_capacity(data.len() + 8);
    if data.len() < 0xfff {
        out.extend((head | (data.len() as u32) << 20).to_le_bytes());
    } else {
        out.extend((head | 0xfff << 20).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
    }
    out.extend(data);
    out
}

pub fn u16s(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}
pub fn u32s(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}
pub fn u16_at(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}
pub fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Control and shape ids are four letters stored backwards.
pub fn four_cc(data: &[u8]) -> String {
    data.get(..4).map_or(String::new(), |b| b.iter().rev().map(|&c| c as char).collect::<String>().trim().to_string())
}

/// The opened compound file with its streams (still as stored).
pub struct Container {
    pub compressed: bool,
    pub flags: u32,
    /// Path (`/BodyText/Section0`) and stored bytes, in directory order.
    pub streams: Vec<(String, Vec<u8>)>,
}

impl Container {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let mut file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| Error::broken(format!("묶음 파일을 열지 못했습니다 ({e})")))?;
        let paths: Vec<String> =
            file.walk().filter(|e| e.is_stream()).map(|e| e.path().to_string_lossy().replace('\\', "/")).collect();
        let mut streams = Vec::with_capacity(paths.len());
        let mut left = bytes.len() as u64;
        for p in paths {
            let mut data = Vec::new();
            let size = file.entry(&p).map_or(0, |e| e.len());
            left = left.checked_sub(size).ok_or_else(|| Error::broken("묶음 파일의 조각들이 서로 겹칩니다"))?;
            file.open_stream(&p)
                .and_then(|mut s| s.read_to_end(&mut data))
                .map_err(|e| Error::broken(format!("{p}를 읽지 못했습니다 ({e})")))?;
            streams.push((p, data));
        }
        let head = streams
            .iter()
            .find(|(p, _)| p == "/FileHeader")
            .map(|(_, d)| d)
            .ok_or_else(|| Error::new(Code::Unsupported, "한글 문서(.hwp)가 아닙니다"))?;
        if !head.starts_with(b"HWP Document File") {
            return Err(Error::new(Code::Unsupported, "한글 문서(.hwp)가 아닙니다"));
        }
        let flags = u32_at(head, 36);
        Ok(Container { compressed: flags & 1 != 0, flags, streams })
    }

    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.streams.iter().find(|(p, _)| p == path).map(|(_, d)| d.as_slice())
    }

    pub fn section_paths(&self) -> Vec<String> {
        let mut v: Vec<(usize, String)> = self
            .streams
            .iter()
            .filter_map(|(p, _)| Some((p.strip_prefix("/BodyText/Section")?.parse().ok()?, p.clone())))
            .collect();
        v.sort();
        v.into_iter().map(|(_, p)| p).collect()
    }

    pub fn unpack(&self, path: &str, budget: &mut Budget) -> Result<Vec<u8>> {
        let raw = self.get(path).ok_or_else(|| Error::broken(format!("{path}가 없습니다")))?;
        if self.compressed {
            Ok(budget.inflate(raw, path)?.0)
        } else {
            budget.take(raw.len(), path)?;
            Ok(raw.to_vec())
        }
    }

    /// What stands behind the packed bytes of a section. 한글 writes a CRC-32 and the length there.
    pub fn trailer(&self, path: &str, budget: &mut Budget) -> Result<Vec<u8>> {
        let raw = self.get(path).unwrap_or_default();
        if !self.compressed {
            return Ok(vec![]);
        }
        let used = budget.inflate(raw, path)?.1;
        Ok(raw[used..].to_vec())
    }

    /// Encrypted text cannot be read at all.
    pub fn refuse_encrypted(&self) -> Result<()> {
        if self.flags & 0x2 != 0 {
            return Err(Error::new(Code::Unsupported, "암호가 걸린 문서입니다"));
        }
        if self.flags & 0x4 != 0 {
            return Err(Error::new(Code::Unsupported, "배포용으로 잠긴 문서입니다"));
        }
        if self.flags & 0x10 != 0 {
            return Err(Error::new(Code::Unsupported, "DRM으로 잠긴 문서입니다"));
        }
        Ok(())
    }
}

pub fn read(bytes: &[u8]) -> Result<Doc> {
    let file = Container::open(bytes)?;
    file.refuse_encrypted()?;
    let mut budget = Budget::default();
    let paths = file.section_paths();
    if paths.is_empty() {
        return Err(Error::broken("본문이 없습니다"));
    }
    let mut doc = Doc {
        format: Format::Hwp,
        sha256: crate::sha256_hex(bytes),
        sections: paths.len(),
        paras: vec![],
        tables: vec![],
        fields: vec![],
        shapes: vec![],
        borders: vec![Border::default()], // ids start at 1
        locked: None,
    };
    if file.flags & 0x4000 != 0 || file.streams.iter().any(|(p, _)| p.starts_with("/ViewText/")) {
        doc.locked = Some("변경 추적이 든 문서입니다".into());
    }
    let info = file.unpack("/DocInfo", &mut budget)?;
    for r in records(&info)? {
        let d = &info[r.data.clone()];
        match r.tag {
            tag::CHAR_SHAPE => {
                // 7×u16 fonts, 7×u8 width, 7×i8 spacing, 7×u8 size, 7×i8 offset, i32 height, u32 attributes
                doc.shapes.push(Shape { underline: u32_at(d, 46) >> 2 & 3 != 0, size: u32_at(d, 42) });
            }
            tag::BORDER_FILL => {
                // u16 attributes, then per side: type u8, width u8, colour u32
                // attribute bits 2–4 and 5–7: the two diagonals
                let side = |i: usize| d.get(2 + i * 6).is_some_and(|&t| t != 0);
                let crossed = u16_at(d, 0) & 0b1111_1100 != 0;
                doc.borders.push(Border { left: side(0), right: side(1), top: side(2), bottom: side(3), crossed });
            }
            _ => {}
        }
    }
    let mut items = 0;
    for (i, path) in paths.iter().enumerate() {
        let stream = file.unpack(path, &mut budget)?;
        let recs = records(&stream)?;
        let mut r = Reader { stream: &stream, recs: &recs, section: i, doc: &mut doc, open_fields: vec![], items: &mut items };
        r.list(0..recs.len(), &Home::Body, 0)?;
    }
    crate::hwpx::finish(&mut doc)?;
    Ok(doc)
}

/// Codes that stand for a CTRL_HEADER record (8 units each).
pub fn is_extended(c: u16) -> bool {
    matches!(c, 1..=3 | 11 | 12 | 14..=18 | 21..=23)
}
/// Codes of a single unit below 32; all others take 8 units.
pub fn is_single(c: u16) -> bool {
    matches!(c, 0 | 10 | 13 | 24..=31)
}

struct Reader<'a> {
    stream: &'a [u8],
    recs: &'a [Rec],
    section: usize,
    doc: &'a mut Doc,
    /// Click-here (or other, `None`) fields without an end mark yet, innermost last.
    open_fields: Vec<Option<FieldId>>,
    items: &'a mut usize,
}

impl Reader<'_> {
    fn data(&self, i: usize) -> &[u8] {
        &self.stream[self.recs[i].data.clone()]
    }

    /// End of the records that belong under record `i`, not past `limit`.
    fn under(&self, i: usize, limit: usize) -> usize {
        let level = self.recs[i].level;
        (i + 1..limit).find(|&k| self.recs[k].level <= level).unwrap_or(limit)
    }

    /// All paragraphs that stand in this range (not the ones inside other paragraphs).
    fn list(&mut self, range: Range<usize>, home: &Home, depth: usize) -> Result<Vec<ParaId>> {
        if depth > 64 {
            return Err(Error::new(Code::TooLarge, "문서 구조가 너무 깊습니다"));
        }
        let mut out = vec![];
        let mut i = range.start;
        while i < range.end {
            if self.recs[i].tag == tag::PARA_HEADER {
                let end = self.under(i, range.end);
                out.push(self.para(i, end, home, depth)?);
                i = end;
            } else {
                i += 1;
            }
        }
        Ok(out)
    }

    fn para(&mut self, header: usize, end: usize, home: &Home, depth: usize) -> Result<ParaId> {
        let level = self.recs[header].level + 1;
        let own = |tag: u16| (header + 1..end).find(|&k| self.recs[k].level == level && self.recs[k].tag == tag);
        let (text, shapes, lines, ranges) =
            (own(tag::PARA_TEXT), own(tag::PARA_CHAR_SHAPE), own(tag::PARA_LINE_SEG), own(tag::PARA_RANGE_TAG));
        let controls: Vec<usize> =
            (header + 1..end).filter(|&k| self.recs[k].level == level && self.recs[k].tag == tag::CTRL_HEADER).collect();
        let runs: Vec<(u32, u32)> = shapes.map_or(vec![], |k| u32s(self.data(k)).chunks_exact(2).map(|c| (c[0], c[1])).collect());
        let units = text.map_or(vec![], |k| u16s(self.data(k)));
        let head = self.data(header);
        let id = self.doc.paras.len();
        let para = Para {
            section: self.section,
            home: home.clone(),
            items: vec![],
            shape: runs.first().map(|r| r.1),
            para_shape: u16_at(head, 8) as u32,
            style: head.get(10).copied().unwrap_or(0) as u32,
            source: Source::Records { header, text, shapes, lines, ranges },
            twin: false,
        };
        *self.items += units.len();
        if *self.items > MAX_ITEMS || id > MAX_PARAS {
            return Err(Error::new(Code::TooLarge, "글이 너무 많습니다"));
        }
        self.doc.paras.push(para);

        let mut next_control = controls.iter().copied();
        let mut items: Vec<Item> = Vec::with_capacity(units.len());
        let (mut u, mut run) = (0, 0);
        while u < units.len() {
            while run + 1 < runs.len() && runs[run + 1].0 as usize <= u {
                run += 1;
            }
            let shape = runs.get(run).map_or(0, |r| r.1);
            let c = units[u];
            let (kind, len) = if c >= 32 {
                match (c, units.get(u + 1)) {
                    (0xd800..=0xdbff, Some(&low @ 0xdc00..=0xdfff)) => {
                        let v = 0x10000 + ((c as u32 - 0xd800) << 10) + (low as u32 - 0xdc00);
                        (Kind::Char(char::from_u32(v).unwrap_or('\u{fffd}')), 2)
                    }
                    _ => (Kind::Char(char::from_u32(c as u32).unwrap_or('\u{fffd}')), 1),
                }
            } else {
                let kind = match c {
                    13 => break, // end of the paragraph
                    9 => Kind::Char('\t'),
                    10 => Kind::Char('\n'),
                    24 => Kind::Char('\u{ad}'),
                    30 => Kind::Char('\u{a0}'),
                    25 | 31 => Kind::Char('\u{2007}'),
                    4 => match self.open_fields.pop() {
                        Some(Some(f)) => {
                            self.doc.fields[f].end = Some((id, items.len()));
                            Kind::FieldEnd(f)
                        }
                        _ => Kind::OtherField(false),
                    },
                    c if is_extended(c) => match next_control.next() {
                        Some(k) => self.control(k, end, id, items.len(), depth)?,
                        None => return Err(Error::broken("글 속 개체의 기록이 없습니다")),
                    },
                    c => Kind::Mark(format!("code{c}")),
                };
                (kind, if is_single(c) { 1 } else { 8 })
            };
            if u + len > units.len() {
                return Err(Error::broken("문단의 글이 중간에 끝났습니다"));
            }
            items.push(Item { kind, at: u..u + len, shape, run: 0 });
            u += len;
        }
        // Controls without a mark in the text: read what they hold, but nothing can point at them.
        for k in next_control {
            self.control(k, end, id, 0, depth)?;
        }
        self.doc.paras[id].items = items;
        Ok(id)
    }

    fn control(&mut self, k: usize, limit: usize, para: ParaId, item: usize, depth: usize) -> Result<Kind> {
        let end = self.under(k, limit);
        let data = self.data(k).to_vec();
        let id = four_cc(&data);
        if id.starts_with('%') {
            let field = (id == "%clk").then(|| {
                let n = u16_at(&data, 9) as usize;
                let command = String::from_utf16_lossy(&u16s(data.get(11..11 + n * 2).unwrap_or_default()));
                self.doc.fields.push(Field {
                    name: (k + 1..end).find(|&i| self.recs[i].tag == tag::CTRL_DATA).map_or(String::new(), |i| field_name(self.data(i))),
                    guide: guide_from_command(&command),
                    touched: u32_at(&data, 4) & 1 << 15 != 0,
                    start: (para, item),
                    end: None,
                    mark: FieldMark::Record(k),
                });
                self.doc.fields.len() - 1
            });
            self.open_fields.push(field);
            self.list(k + 1..end, &Home::Other { place: "메모", counted: false }, depth + 1)?;
            return Ok(field.map_or(Kind::OtherField(true), Kind::FieldStart));
        }
        if id == "tbl" {
            return self.table(k, end, para, depth);
        }
        let place = match id.as_str() {
            "head" => "머리말",
            "foot" => "꼬리말",
            "fn" => "각주",
            "en" => "미주",
            "tcmt" => "숨은 설명",
            "secd" => "바탕쪽",
            _ => "글상자",
        };
        // A group's text boxes are not counted, as in the engine.
        let group = (k + 1..end).find(|&i| self.recs[i].tag == tag::SHAPE_COMPONENT).is_some_and(|i| four_cc(self.data(i)) == "$con");
        let around = matches!(self.doc.paras[para].home, Home::Body | Home::Other { counted: true, .. });
        let counted = around && !group && id != "tcmt" && id != "secd";
        self.list(k + 1..end, &Home::Other { place, counted }, depth + 1)?;
        Ok(Kind::Object(id))
    }

    fn table(&mut self, k: usize, end: usize, para: ParaId, depth: usize) -> Result<Kind> {
        let level = self.recs[k].level + 1;
        let direct = |tag: u16, from: usize| (from..end).find(|&i| self.recs[i].level == level && self.recs[i].tag == tag);
        let head = direct(tag::TABLE, k + 1).ok_or_else(|| Error::broken("표의 기록이 없습니다"))?;
        let d = self.data(head);
        let (rows, cols) = (u16_at(d, 4) as u32, u16_at(d, 6) as u32);
        let table = self.doc.tables.len();
        self.doc.tables.push(Table { para, top: None, rows, cols, cells: vec![], grid: vec![], inner: 0 });
        self.list(k + 1..head, &Home::Other { place: "표나 그림의 설명", counted: false }, depth + 1)?;
        let starts: Vec<usize> =
            (head + 1..end).filter(|&i| self.recs[i].level == level && self.recs[i].tag == tag::LIST_HEADER).collect();
        for (n, &i) in starts.iter().enumerate() {
            // u16 paragraphs, u32 attributes, u16 cell flags, u16 col, u16 row, u16 col span,
            // u16 row span, u32 width, u32 height, 4×u16 margins, u16 border style
            let d = self.data(i);
            let cell = Cell {
                col: u16_at(d, 8) as u32,
                row: u16_at(d, 10) as u32,
                col_span: u16_at(d, 12).max(1) as u32,
                row_span: u16_at(d, 14).max(1) as u32,
                width: u32_at(d, 16),
                height: u32_at(d, 20),
                locked: u16_at(d, 6) & 2 != 0,
                border_fill: u16_at(d, 32) as u32,
                paras: vec![],
            };
            self.doc.tables[table].cells.push(cell);
            let stop = starts.get(n + 1).copied().unwrap_or(end);
            let paras = self.list(i + 1..stop, &Home::Cell { table, cell: n }, depth + 1)?;
            self.doc.tables[table].cells[n].paras = paras;
        }
        Ok(Kind::Table(table))
    }
}

/// CTRL_DATA parameter set: item 0x4000 is the field's name.
fn field_name(d: &[u8]) -> String {
    // u16 set id, i16 count, (u16 padding), then items: u16 id, u16 type, value
    let units = u16s(d);
    let Some(at) = units.windows(2).position(|w| w[0] == 0x4000 && w[1] == 1) else { return String::new() };
    let n = units.get(at + 2).copied().unwrap_or(0) as usize;
    String::from_utf16_lossy(units.get(at + 3..at + 3 + n).unwrap_or_default())
}
