//! Puts text into paragraphs by changing only those paragraphs' own bytes or records.
//! Everything else in the package is copied as stored.
use crate::doc::*;
use crate::error::{Code, Error, Result};
use crate::hwp::{self, Container, Rec, tag};
use crate::inflate::{Budget, deflate, seal};
use crate::xml::{attr_span, escape};
use crate::zip::Archive;
use std::io::{Cursor, Write};
use std::ops::Range;

/// Replace items `range` of a paragraph (all of them plain characters) with `text`.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub para: ParaId,
    pub range: Range<usize>,
    /// `\n` becomes a line break inside the paragraph.
    pub text: String,
    /// The click-here field this edit fills (`true`: marked as touched) or empties again (`false`).
    pub field: Option<(FieldId, bool)>,
}

/// Which character shape the new text gets: the one of the text it replaces, else of the
/// neighbour it is typed against, else the paragraph's.
pub fn shape_for(para: &Para, range: &Range<usize>) -> Option<u32> {
    if !range.is_empty() {
        return Some(para.items[range.start].shape);
    }
    let before = range.start.checked_sub(1).and_then(|i| para.items.get(i));
    let after = para.items.get(range.start);
    match (before, after) {
        (Some(b), _) if b.ch().is_some() => Some(b.shape),
        (_, Some(a)) if a.ch().is_some() => Some(a.shape),
        (Some(b), _) => Some(b.shape),
        (_, Some(a)) => Some(a.shape),
        (None, None) => para.shape,
    }
}

fn validate(doc: &Doc, edits: &[Edit]) -> Result<()> {
    if let Some(why) = &doc.locked {
        return Err(Error::new(Code::Unsupported, format!("{why}. 읽기만 할 수 있습니다")));
    }
    let mut order: Vec<&Edit> = edits.iter().collect();
    order.sort_by_key(|e| (e.para, e.range.start, e.range.end));
    let clash = |w: &[&Edit]| w[0].para == w[1].para && (w[0].range == w[1].range || w[1].range.start < w[0].range.end);
    if order.windows(2).any(clash) {
        return Err(Error::new(Code::BadParams, "같은 자리를 두 번 고치려 합니다"));
    }
    for e in edits {
        let para = doc.paras.get(e.para).ok_or_else(|| Error::new(Code::NotFound, "없는 문단입니다"))?;
        if e.range.start > e.range.end || e.range.end > para.items.len() {
            return Err(Error::new(Code::BadParams, "문단 밖을 가리킵니다"));
        }
        if para.items[e.range.clone()].iter().any(|i| i.ch().is_none()) {
            return Err(Error::new(Code::Unsupported, "그림이나 표시가 섞인 자리는 바꾸지 않습니다"));
        }
        if let Some(bad) = e.text.chars().find(|&c| (c.is_control() && c != '\n') || matches!(c, '\u{fffe}' | '\u{ffff}')) {
            return Err(Error::new(Code::BadParams, format!("넣을 수 없는 글자가 있습니다 (U+{:04X})", bad as u32)));
        }
    }
    Ok(())
}

/// The new file. `doc` must be the reading of `bytes`.
pub fn apply(bytes: &[u8], doc: &Doc, edits: &[Edit]) -> Result<Vec<u8>> {
    validate(doc, edits)?;
    match doc.format {
        Format::Hwpx => apply_hwpx(bytes, doc, edits),
        Format::Hwp => apply_hwp(bytes, doc, edits),
    }
}

// ---------------------------------------------------------------- HWPX

struct Patch {
    at: Range<usize>,
    with: String,
}

fn apply_hwpx(bytes: &[u8], doc: &Doc, edits: &[Edit]) -> Result<Vec<u8>> {
    let zip = Archive::open(bytes)?;
    let names = crate::hwpx::section_names(&zip);
    let mut budget = Budget::default();
    let mut changed = Vec::new();
    for (s, name) in names.iter().enumerate() {
        let mine: Vec<&Edit> = edits.iter().filter(|e| doc.paras[e.para].section == s).collect();
        if mine.is_empty() {
            continue;
        }
        let entry = zip.find(name).expect("listed");
        let src = crate::hwpx::utf8(zip.read(entry, &mut budget)?, name)?;
        let mut patches = Vec::new();
        for e in &mine {
            patch_paragraph(&src, doc, e, &mut patches)?;
        }
        let mut lines: Vec<Range<usize>> = mine
            .iter()
            .filter_map(|e| match &doc.paras[e.para].source {
                Source::Xml { lines, .. } => lines.clone(),
                _ => None,
            })
            .collect();
        lines.sort_by_key(|r| r.start);
        lines.dedup();
        patches.extend(lines.into_iter().map(|at| Patch { at, with: String::new() }));
        // Stable: two insertions at one place keep the order they were asked in.
        patches.sort_by_key(|p| (p.at.start, p.at.end));
        let mut out = String::with_capacity(src.len() + 256);
        let mut pos = 0;
        for p in &patches {
            if p.at.start < pos {
                return Err(Error::new(Code::Failed, "고칠 자리가 서로 겹칩니다"));
            }
            out.push_str(&src[pos..p.at.start]);
            out.push_str(&p.with);
            pos = p.at.end;
        }
        out.push_str(&src[pos..]);
        changed.push((name.clone(), out.into_bytes()));
    }
    zip.rewrite(&changed)
}

fn patch_paragraph(src: &str, doc: &Doc, e: &Edit, out: &mut Vec<Patch>) -> Result<()> {
    let para = &doc.paras[e.para];
    let Source::Xml { prefix, runs, .. } = &para.source else {
        return Err(Error::new(Code::Failed, "문단의 자리를 모릅니다"));
    };
    let text = escape(&e.text).replace('\n', &format!("<{prefix}lineBreak/>"));
    let element = format!("<{prefix}t>{text}</{prefix}t>");
    let items = &para.items;
    if let Some((f, touched)) = e.field
        && let FieldMark::Xml { start_tag } = &doc.fields[f].mark
    {
        match attr_span(src, start_tag, "dirty") {
            Some(at) => out.push(Patch { at, with: (touched as u8).to_string() }),
            None if !touched => {}
            None => {
                let end = start_tag.end - if src[start_tag.clone()].ends_with("/>") { 2 } else { 1 };
                out.push(Patch { at: end..end, with: " dirty=\"1\"".into() });
            }
        }
    }
    if !e.range.is_empty() {
        for (n, i) in items[e.range.clone()].iter().enumerate() {
            out.push(Patch { at: i.at.clone(), with: if n == 0 { text.clone() } else { String::new() } });
        }
        return Ok(());
    }
    let before = e.range.start.checked_sub(1).and_then(|i| items.get(i));
    let after = items.get(e.range.start);
    let inside = |i: &Item| matches!(i.kind, Kind::Char(_) | Kind::Mark(_));
    let (at, with) = match (before, after) {
        (Some(b), _) if b.ch().is_some() => (b.at.end, text),
        (_, Some(a)) if a.ch().is_some() => (a.at.start, text),
        (Some(b), _) if inside(b) => (b.at.end, text),
        (Some(b), _) => (b.at.end, element),
        (_, Some(a)) if inside(a) => (a.at.start, text),
        (_, Some(a)) => (a.at.start, element),
        (None, None) => {
            let run = runs.first().ok_or_else(|| Error::new(Code::Unsupported, "글자 모양 정보가 없는 문단이라 채우지 않습니다"))?;
            if run.empty {
                // `<hp:run charPrIDRef="8"/>` → open it up
                let tag = &src[run.start_tag.clone()];
                let name = &tag[1..tag.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(tag.len())];
                let head = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
                out.push(Patch { at: run.start_tag.clone(), with: format!("{head}>{element}</{name}>") });
                return Ok(());
            }
            (run.start_tag.end, element)
        }
    };
    out.push(Patch { at: at..at, with });
    Ok(())
}

// ---------------------------------------------------------------- HWP

fn apply_hwp(bytes: &[u8], doc: &Doc, edits: &[Edit]) -> Result<Vec<u8>> {
    let file = Container::open(bytes)?;
    let mut budget = Budget::default();
    let mut changed: Vec<(String, Vec<u8>)> = Vec::new();
    for (s, path) in file.section_paths().iter().enumerate() {
        let mut mine: Vec<&Edit> = edits.iter().filter(|e| doc.paras[e.para].section == s).collect();
        if mine.is_empty() {
            continue;
        }
        mine.sort_by_key(|e| (e.para, e.range.start));
        let stream = file.unpack(path, &mut budget)?;
        let recs = hwp::records(&stream)?;
        // Record index → its new bytes (empty = drop), and bytes to add after a record.
        let mut fresh: Vec<Option<Vec<u8>>> = vec![None; recs.len()];
        for group in mine.chunk_by(|a, b| a.para == b.para) {
            rebuild(&stream, &recs, &doc.paras[group[0].para], group, &mut fresh)?;
        }
        for (f, touched) in mine.iter().filter_map(|e| e.field) {
            if let FieldMark::Record(k) = doc.fields[f].mark {
                let mut d = stream[recs[k].data.clone()].to_vec();
                if d.len() >= 8 {
                    // bit 15: the field has been typed in
                    d[5] = d[5] & 0x7f | (touched as u8) << 7;
                }
                fresh[k] = Some(hwp::record_bytes(recs[k].tag, recs[k].level, &d));
            }
        }
        let mut out = Vec::with_capacity(stream.len() + 256);
        for (r, f) in recs.iter().zip(&fresh) {
            match f {
                Some(b) => out.extend(b),
                None => out.extend(&stream[r.raw.clone()]),
            }
        }
        changed.push((path.clone(), if file.compressed { pack(&file, path, &stream, &out)? } else { out }));
    }
    let fail = |e: std::io::Error| Error::new(Code::Failed, format!("묶음 파일을 쓰지 못했습니다 ({e})"));
    let mut cfb = cfb::CompoundFile::open(Cursor::new(bytes.to_vec())).map_err(fail)?;
    for (path, data) in &changed {
        cfb.create_stream(path).and_then(|mut s| s.write_all(data).and_then(|()| s.flush())).map_err(fail)?;
    }
    cfb.flush().map_err(fail)?;
    Ok(cfb.into_inner().into_inner())
}

/// Packed as 한글 packs it: with a new seal behind it when the old one was sealed.
fn pack(file: &Container, path: &str, old: &[u8], new: &[u8]) -> Result<Vec<u8>> {
    let trailer = file.trailer(path, &mut Budget::default())?;
    let mut out = deflate(new);
    if trailer.starts_with(&seal(old)) {
        out.extend(seal(new));
        out.extend(&trailer[8..]);
    } else {
        out.extend(&trailer);
    }
    Ok(out)
}

/// New records for one paragraph; `edits` are sorted and do not overlap.
fn rebuild(stream: &[u8], recs: &[Rec], para: &Para, edits: &[&Edit], fresh: &mut [Option<Vec<u8>>]) -> Result<()> {
    let Source::Records { header, text, shapes, lines, ranges } = para.source else {
        return Err(Error::new(Code::Failed, "문단의 자리를 모릅니다"));
    };
    let data = |k: usize| &stream[recs[k].data.clone()];
    let level = recs[header].level + 1;
    let old = text.map_or(vec![13], |k| hwp::u16s(data(k)));
    let old_shapes: Vec<(u32, u32)> =
        shapes.map_or(vec![], |k| hwp::u32s(data(k)).chunks_exact(2).map(|c| (c[0], c[1])).collect());
    if old_shapes.is_empty() {
        return Err(Error::new(Code::Unsupported, "글자 모양 정보가 없는 문단이라 채우지 않습니다"));
    }
    let shape_at = |u: usize| old_shapes.iter().rev().find(|s| s.0 as usize <= u).unwrap_or(&old_shapes[0]).1;

    let mut units: Vec<u16> = Vec::with_capacity(old.len() + 64);
    let mut shape: Vec<u32> = Vec::with_capacity(old.len() + 64);
    // For moving range marks: old position → new position.
    let mut moves: Vec<(Range<usize>, usize)> = Vec::new();
    let mut pos = 0;
    let unit_at = |i: usize| match para.items.get(i) {
        Some(item) => item.at.start,
        None => para.items.last().map_or(0, |l| l.at.end),
    };
    for e in edits {
        let from = unit_at(e.range.start);
        let to = if e.range.is_empty() { from } else { para.items[e.range.end - 1].at.end };
        for u in pos..from {
            units.push(old[u]);
            shape.push(shape_at(u));
        }
        let id = shape_for(para, &e.range).unwrap_or(old_shapes[0].1);
        let n = units.len();
        units.extend(e.text.encode_utf16());
        shape.resize(units.len(), id);
        moves.push((from..to, units.len() - n));
        pos = to;
    }
    for (u, &c) in old.iter().enumerate().skip(pos) {
        units.push(c);
        shape.push(shape_at(u));
    }
    if units.last() != Some(&13) {
        units.push(13);
        shape.push(*shape.last().unwrap_or(&old_shapes[0].1));
    }
    let moved = |p: u32| -> u32 {
        let p = p as usize;
        let mut delta = 0i64;
        for (r, len) in &moves {
            if p >= r.end && (p > r.start || r.is_empty()) {
                delta += *len as i64 - r.len() as i64;
            } else if p > r.start {
                return (r.start as i64 + delta) as u32;
            }
        }
        (p as i64 + delta) as u32
    };

    let mut runs: Vec<u32> = Vec::new();
    let mut last = None;
    for (u, &s) in shape.iter().enumerate() {
        if last != Some(s) {
            runs.extend([u as u32, s]);
            last = Some(s);
        }
    }

    let mut head = data(header).to_vec();
    if head.len() < 18 {
        return Err(Error::broken("문단의 머리 기록이 짧습니다"));
    }
    let last_mark = hwp::u32_at(&head, 0) & 0x8000_0000;
    head[..4].copy_from_slice(&(units.len() as u32 | last_mark).to_le_bytes());
    // Bits of the single-unit marks follow the text; all others belong to controls that stay.
    let mut mask = hwp::u32_at(&head, 4);
    for code in [10u16, 24, 25, 30, 31] {
        mask = mask & !(1 << code) | (units_has(&units, code) as u32) << code;
    }
    if !units_has(&units, 9) {
        mask &= !(1 << 9);
    }
    head[4..8].copy_from_slice(&mask.to_le_bytes());
    head[12..14].copy_from_slice(&((runs.len() / 2) as u16).to_le_bytes());
    head[16..18].copy_from_slice(&0u16.to_le_bytes()); // no line layout: 한글 lays the paragraph out again

    let units_bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let run_bytes: Vec<u8> = runs.iter().flat_map(|u| u.to_le_bytes()).collect();
    let mut head_out = hwp::record_bytes(tag::PARA_HEADER, recs[header].level, &head);
    let text_out = hwp::record_bytes(tag::PARA_TEXT, level, &units_bytes);
    match text {
        Some(k) => fresh[k] = Some(text_out),
        None => head_out.extend(text_out),
    }
    fresh[header] = Some(head_out);
    fresh[shapes.expect("checked above")] = Some(hwp::record_bytes(tag::PARA_CHAR_SHAPE, level, &run_bytes));
    if let Some(k) = lines {
        fresh[k] = Some(Vec::new());
    }
    if let Some(k) = ranges {
        let marks: Vec<u8> = hwp::u32s(data(k))
            .chunks_exact(3)
            .flat_map(|m| [moved(m[0]), moved(m[1]), m[2]])
            .flat_map(|v| v.to_le_bytes())
            .collect();
        fresh[k] = Some(hwp::record_bytes(tag::PARA_RANGE_TAG, level, &marks));
    }
    Ok(())
}

/// Is this code used as a mark (not as the inside of an 8-unit control)?
fn units_has(units: &[u16], code: u16) -> bool {
    let mut u = 0;
    while u < units.len() {
        let c = units[u];
        if c == code {
            return true;
        }
        u += if c < 32 && !hwp::is_single(c) { 8 } else { 1 };
    }
    false
}
