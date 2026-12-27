//! Is the copy the original plus exactly the asked changes? Reads both files from their bytes and
//! uses nothing the editor computed: the expected shapes and positions are worked out here again,
//! and the asked values are read back from the copy.
use crate::blank::{Blank, Part, Target, Tick};
use crate::doc::*;
use crate::edit::Edit;
use crate::error::{Code, Error, Result};
use crate::hwp::{self, Container, tag};
use crate::inflate::{Budget, seal};
use crate::zip::Archive;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::ops::Range;

/// What a caller asked for one blank.
pub struct Asked<'a> {
    pub blank: &'a Blank,
    pub value: &'a str,
}

/// All differences that nobody asked for, in Korean; empty = the copy is good.
pub fn unexpected(original: &[u8], copy: &[u8], edits: &[Edit], asked: &[Asked]) -> Result<Vec<String>> {
    let a = crate::read(original)?;
    let b = match crate::read(copy) {
        Ok(b) => b,
        Err(e) => return Ok(vec![format!("사본을 다시 열지 못했습니다: {}", e.message_ko)]),
    };
    let mut out = Vec::new();
    if a.format != b.format {
        return Ok(vec!["형식이 바뀌었습니다".into()]);
    }
    let moves = Moves::new(edits);
    model(&a, &b, &moves, &mut out);
    if !out.is_empty() {
        return Ok(out);
    }
    match a.format {
        Format::Hwpx => package(original, copy, &a, &b, &moves, &mut out)?,
        Format::Hwp => container(original, copy, &a, &b, &moves, &mut out)?,
    }
    for x in asked {
        if let Some(problem) = value_is_there(&a, &b, &moves, x) {
            out.push(format!("{} 「{}」: {problem}", x.blank.id, x.blank.label));
        }
    }
    Ok(out)
}

/// Fails with `E_CHECK_FAILED` unless the copy is exactly what was asked.
pub fn require(original: &[u8], copy: &[u8], edits: &[Edit], asked: &[Asked]) -> Result<()> {
    let bad = unexpected(original, copy, edits, asked)?;
    if bad.is_empty() {
        return Ok(());
    }
    Err(Error::new(Code::CheckFailed, "저장 검사에 걸려 저장하지 않았습니다").with(bad.into_iter().take(20).collect()))
}

/// The asked changes by paragraph, and where untouched items stand afterwards.
struct Moves<'a> {
    by_para: BTreeMap<ParaId, Vec<&'a Edit>>,
    fields: BTreeMap<FieldId, bool>,
}

impl<'a> Moves<'a> {
    fn new(edits: &'a [Edit]) -> Self {
        let mut by_para: BTreeMap<ParaId, Vec<&Edit>> = BTreeMap::new();
        for e in edits {
            by_para.entry(e.para).or_default().push(e);
        }
        by_para.values_mut().for_each(|v| v.sort_by_key(|e| (e.range.start, e.range.end)));
        Moves { by_para, fields: edits.iter().filter_map(|e| e.field).collect() }
    }
    fn of(&self, p: ParaId) -> &[&'a Edit] {
        self.by_para.get(&p).map_or(&[], |v| v.as_slice())
    }
    /// Position in the copy of the border before item `i`. At a place where text was put in,
    /// `after` chooses the side.
    fn border(&self, p: ParaId, i: usize, after: bool) -> usize {
        let mut at = i as isize;
        for e in self.of(p) {
            if e.range.end < i || e.range.end == i && (after || !e.range.is_empty()) {
                at += e.text.chars().count() as isize - e.range.len() as isize;
            }
        }
        at.max(0) as usize
    }
    /// (item of the original, item of the copy) for all items nobody asked to change.
    fn untouched(&self, p: ParaId, len: usize) -> Vec<(usize, usize)> {
        let (mut out, mut i, mut j) = (Vec::with_capacity(len), 0, 0);
        for e in self.of(p) {
            while i < e.range.start {
                out.push((i, j));
                (i, j) = (i + 1, j + 1);
            }
            i = e.range.end;
            j += e.text.chars().count();
        }
        out.extend((i..len).map(|k| (k, j + k - i)));
        out
    }
    /// Fields that change in these paragraphs: marks point into the file of their own section.
    fn fields_in<'b>(&'b self, doc: &'b Doc, changed: &'b BTreeSet<ParaId>) -> impl Iterator<Item = FieldId> + 'b {
        self.fields.keys().copied().filter(|&f| changed.contains(&doc.fields[f].start.0))
    }
    fn sections(&self, doc: &Doc, section: usize) -> BTreeSet<ParaId> {
        self.by_para.keys().copied().filter(|&p| doc.paras[p].section == section).collect()
    }
}

fn where_is(doc: &Doc, p: ParaId) -> String {
    match doc.paras[p].home {
        Home::Body => format!("{}번째 문단", p + 1),
        Home::Cell { table, cell } => {
            let c = &doc.tables[table].cells[cell];
            format!("표의 {}행 {}열", c.row + 1, c.col + 1)
        }
        Home::Other { place, .. } => place.to_string(),
    }
}

/// Words, objects, character shapes, cells and fields: same everywhere, and as asked where asked.
fn model(a: &Doc, b: &Doc, moves: &Moves, out: &mut Vec<String>) {
    if a.paras.len() != b.paras.len() {
        out.push(format!("문단 수가 {}개에서 {}개로 바뀌었습니다", a.paras.len(), b.paras.len()));
        return;
    }
    if a.sections != b.sections || a.shapes != b.shapes || a.borders != b.borders {
        out.push("구역이나 글자 모양 목록이 바뀌었습니다".into());
    }
    for (p, (x, y)) in a.paras.iter().zip(&b.paras).enumerate() {
        let edits = moves.of(p);
        let added: usize = edits.iter().map(|e| e.text.chars().count()).sum();
        let gone: usize = edits.iter().map(|e| e.range.len()).sum();
        let same = |(i, j): (usize, usize)| x.items[i].kind == y.items[j].kind && x.items[i].shape == y.items[j].shape;
        if x.items.len() + added != y.items.len() + gone || !moves.untouched(p, x.items.len()).into_iter().all(same) {
            out.push(format!("{}: 건드리지 않을 글이 바뀌었습니다", where_is(a, p)));
            continue;
        }
        for e in edits {
            let from = moves.border(p, e.range.start, false);
            let new = &y.items[from..from + e.text.chars().count()];
            if !new.iter().map(|i| i.ch()).eq(e.text.chars().map(Some)) {
                out.push(format!("{}: 부탁한 글과 다르게 들어갔습니다", where_is(a, p)));
            }
            // It must look like the text it replaces, or like a neighbour, or like the paragraph.
            let mut fine: Vec<u32> = x.items[e.range.clone()].iter().map(|i| i.shape).collect();
            if fine.is_empty() {
                let near = [e.range.start.checked_sub(1), Some(e.range.start)];
                fine.extend(near.into_iter().flatten().filter_map(|i| x.items.get(i)).map(|i| i.shape));
            }
            if fine.is_empty() {
                fine.extend(x.shape);
            }
            if new.iter().any(|i| !fine.contains(&i.shape)) || new.windows(2).any(|w| w[0].shape != w[1].shape) {
                out.push(format!("{}: 넣은 글의 모양이 다릅니다", where_is(a, p)));
            }
        }
        if x.home != y.home || x.para_shape != y.para_shape || x.style != y.style || x.section != y.section || x.twin != y.twin {
            out.push(format!("{}: 문단 모양이나 자리가 바뀌었습니다", where_is(a, p)));
        }
    }
    let same_cell = |x: &Cell, y: &Cell| {
        (x.row, x.col, x.row_span, x.col_span, x.width, x.height, x.locked, x.border_fill, &x.paras)
            == (y.row, y.col, y.row_span, y.col_span, y.width, y.height, y.locked, y.border_fill, &y.paras)
    };
    if a.tables.len() != b.tables.len()
        || a.tables.iter().zip(&b.tables).any(|(x, y)| {
            (x.para, x.rows, x.cols, x.cells.len()) != (y.para, y.rows, y.cols, y.cells.len())
                || !x.cells.iter().zip(&y.cells).all(|(x, y)| same_cell(x, y))
        })
    {
        out.push("표의 모양이 바뀌었습니다".into());
    }
    if a.fields.len() != b.fields.len()
        || a.fields.iter().zip(&b.fields).enumerate().any(|(i, (x, y))| {
            let touched = moves.fields.get(&i).copied().unwrap_or(x.touched);
            x.name != y.name || x.guide != y.guide || touched != y.touched || x.end.is_some() != y.end.is_some()
        })
    {
        out.push("누름틀이 바뀌었습니다".into());
    }
}

// ---------------------------------------------------------------- the asked value, read back

fn value_is_there(a: &Doc, b: &Doc, moves: &Moves, asked: &Asked) -> Option<String> {
    let want = asked.value.replace("\r\n", "\n");
    let want = want.trim_matches(['\n', '\r']);
    let read = |p: ParaId, r: Range<usize>| -> String {
        let (from, to) = (moves.border(p, r.start, false), moves.border(p, r.end, true));
        b.paras[p].items.get(from..to.max(from)).unwrap_or_default().iter().filter_map(Item::ch).collect()
    };
    let spaces = |c: char| is_space(c);
    let got = match &asked.blank.target {
        Target::Sign => return Some("서명 자리는 채우지 않습니다".into()),
        Target::Field(f) => {
            let (field, start) = (&b.fields[*f], b.fields[*f].start);
            let end = field.end.filter(|e| e.0 == start.0).map_or(start.1 + 1, |e| e.1);
            let text: String = b.paras[start.0].items[start.1..end].iter().filter_map(Item::ch).collect();
            if !field.touched {
                return Some("누름틀이 채워졌다고 표시되지 않았습니다".into());
            }
            text
        }
        Target::Cell(p) => {
            let Home::Cell { table, cell } = b.paras[*p].home else { return Some("표의 칸이 아닙니다".into()) };
            b.cell_text(table, cell).trim_matches(|c| spaces(c) || c == '\n').to_string()
        }
        Target::Gap { para, range, .. } => read(*para, range.clone()).trim_matches(|c| spaces(c) || matches!(c, '_' | '＿')).to_string(),
        Target::Digits { para, boxes } => {
            let got: String = boxes.iter().map(|&i| read(*para, i..i + 1)).collect();
            let plain = |s: &str| s.chars().filter(|c| !matches!(c, '-' | '–') && !c.is_whitespace()).collect::<String>();
            return (got != plain(want)).then(|| format!("「{got}」로 들어갔습니다"));
        }
        Target::Box { para, range, tick } => {
            let mark = match tick {
                Tick::Square => "☑",
                Tick::Bracket => "√",
                Tick::Paren => "○",
            };
            let got = read(*para, range.clone());
            return (got.trim_matches(spaces) != mark).then(|| "네모가 골라지지 않았습니다".into());
        }
        Target::Date { para, parts } => {
            // A person reads the whole line: numbers beside the date would become part of it.
            let line = read(*para, asked.blank.at.1.clone());
            let (from, to) = (moves.border(*para, asked.blank.at.1.start, false), moves.border(*para, asked.blank.at.1.end, true));
            let all: Vec<char> = b.paras[*para].items.iter().map(|i| i.ch().unwrap_or('\0')).collect();
            let digits = |c: &&char| c.is_numeric();
            let unseen = |c: &&char| matches!(**c, '\0' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{ad}');
            let front = all[..from].iter().rev().filter(|c| !unseen(c)).collect::<Vec<_>>();
            let year = |v: &[&char]| v.iter().copied().take_while(digits).count() == 4;
            let glued = line.starts_with(|c: char| c.is_ascii_digit()) && front.first().is_some_and(digits);
            let near = front.iter().copied().take_while(|c| !c.is_alphanumeric() && **c != '\n').take(4).count();
            let open = parts.last().is_some_and(|p| p.part != Part::Day);
            let behind = all[to..].iter().filter(|c| !unseen(c) && !is_space(**c)).next().is_some_and(|c| c.is_numeric());
            if glued || year(&front[near.min(front.len())..]) || open && behind {
                return Some("날짜 바로 옆에 다른 숫자가 있습니다".into());
            }
            return date_is_there(&line, &a.paras[*para], parts, want);
        }
    };
    let trimmed = want.trim_matches(|c| spaces(c) || c == '\n');
    (got.trim_matches(spaces) != trimmed).then(|| format!("「{}」로 들어갔습니다", got.chars().take(40).collect::<String>()))
}

/// Read the finished date as a person would and compare it with the asked one.
fn date_is_there(line: &str, before: &Para, parts: &[crate::blank::DatePart], want: &str) -> Option<String> {
    let numbers = |s: &str| -> Vec<String> { s.split(|c: char| !c.is_ascii_digit()).filter(|d| !d.is_empty()).map(String::from).collect() };
    // `2026   년`: gaps never leave a number in two pieces, so the digits read in order are the parts.
    let (got, asked) = (numbers(line), numbers(want));
    let [y, m, d] = &asked[..] else { return Some("날짜를 읽지 못했습니다".into()) };
    if got.len() != parts.len() {
        return Some(format!("날짜가 「{}」로 들어갔습니다", line.trim()));
    }
    let number = |s: &str| s.parse::<u32>().unwrap_or(u32::MAX);
    for (p, g) in parts.iter().zip(&got) {
        let fine = match p.part {
            // Two digits may stand for a year only where the form itself had printed them.
            Part::Year if g.chars().count() == 2 => {
                p.gap.is_none() && before.text().contains(g.as_str()) && number(g) == number(y) % 100
            }
            Part::Year => number(g) == number(y) && g.chars().count() == 4,
            Part::Month => number(g) == number(m),
            Part::Day => number(g) == number(d),
        };
        if !fine {
            return Some(format!("날짜가 「{}」로 들어갔습니다", line.trim()));
        }
    }
    None
}

// ---------------------------------------------------------------- HWPX bytes

/// Every other file in the package is byte for byte the same, and so is every byte of the section
/// outside the changed text and the line layout of the changed paragraphs.
fn package(original: &[u8], copy: &[u8], a: &Doc, b: &Doc, moves: &Moves, out: &mut Vec<String>) -> Result<()> {
    let (x, y) = (Archive::open(original)?, Archive::open(copy)?);
    let names = |z: &Archive| z.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    if names(&x) != names(&y) || x.order() != y.order() || x.comment() != y.comment() {
        out.push("문서 묶음 속 파일 목록이 바뀌었습니다".into());
        return Ok(());
    }
    let sections = crate::hwpx::section_names(&x);
    let (mut bx, mut by) = (Budget::default(), Budget::default());
    for (e, f) in x.entries.iter().zip(&y.entries) {
        if x.about(e) != y.about(f) {
            out.push(format!("{}의 날짜나 속성이 바뀌었습니다", e.name));
        }
        let (p, q) = (x.read(e, &mut bx)?, y.read(f, &mut by)?);
        let section = sections.iter().position(|n| *n == e.name);
        let changed = section.map(|s| moves.sections(a, s)).unwrap_or_default();
        if changed.is_empty() {
            if p != q {
                out.push(format!("{}의 내용이 바뀌었습니다", e.name));
            }
            continue;
        }
        let (p, q) = (crate::hwpx::utf8(p, &e.name)?, crate::hwpx::utf8(q, &f.name)?);
        if skeleton(&p, a, &changed, moves) != skeleton(&q, b, &changed, moves) {
            out.push(format!("{}에서 채운 글 말고 다른 것도 바뀌었습니다", e.name));
        }
        for &para in &changed {
            if !same_inside(&p, &q, &a.paras[para], &b.paras[para], &moves.untouched(para, a.paras[para].items.len())) {
                out.push(format!("{}: 글 속 표시(탭, 형광펜 등)가 바뀌었습니다", where_is(a, para)));
            }
        }
    }
    Ok(())
}

/// Tabs, marks and letters nobody asked to change are spelled the same, and so are the tags of
/// the text elements around them.
fn same_inside(p: &str, q: &str, x: &Para, y: &Para, untouched: &[(usize, usize)]) -> bool {
    let (Source::Xml { runs: r, .. }, Source::Xml { runs: s, .. }) = (&x.source, &y.source) else { return false };
    let inside = |runs: &[Run], i: &Item| runs.get(i.run).is_some_and(|r| r.texts.iter().any(|t| t.start <= i.at.start && i.at.end <= t.end));
    let spelled = untouched.iter().all(|&(i, j)| {
        let (i, j) = (&x.items[i], &y.items[j]);
        inside(r, i) == inside(s, j) && (!inside(r, i) || p[i.at.clone()] == q[j.at.clone()])
    });
    // `<hp:t charStyleIDRef="7">`: each such tag is still there, in the same order.
    let tags = |src: &str, runs: &[Run]| -> Vec<String> {
        let all = runs.iter().flat_map(|r| &r.texts).map(|t| src[t.start..].split_inclusive('>').next().unwrap_or("").to_string());
        all.filter(|t| t.contains('=')).collect()
    };
    spelled && tags(p, r) == tags(q, s)
}

/// The section without the changed paragraphs' own `<t>` elements and line layout.
fn skeleton(src: &str, doc: &Doc, changed: &BTreeSet<ParaId>, moves: &Moves) -> String {
    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    for &p in changed {
        let Source::Xml { runs, lines, .. } = &doc.paras[p].source else { continue };
        cuts.extend(lines.iter().map(|r| (r.clone(), String::new())));
        for r in runs {
            cuts.extend(r.texts.iter().map(|t| (t.clone(), String::new())));
            if r.empty {
                // `<run …/>` and `<run …></run>` say the same
                let tag = &src[r.start_tag.clone()];
                let name = &tag[1..tag.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(1)];
                let head = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
                cuts.push((r.start_tag.clone(), format!("{head}></{name}>")));
            }
        }
    }
    for f in moves.fields_in(doc, changed) {
        if let FieldMark::Xml { start_tag } = &doc.fields[f].mark
            && let Some(at) = crate::xml::attr_span(src, start_tag, "dirty")
        {
            // the whole attribute: it may be new in the copy
            let from = src[..at.start].rfind(|c: char| c.is_ascii_whitespace()).unwrap_or(at.start);
            cuts.push((from..at.end + 1, String::new()));
        }
    }
    cuts.sort_by_key(|c| c.0.start);
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for (r, with) in cuts {
        out.push_str(&src[pos..r.start]);
        out.push_str(&with);
        pos = r.end;
    }
    out.push_str(&src[pos..]);
    out
}

// ---------------------------------------------------------------- HWP records

/// Every other stream is the same, and so is every record that is not the text, character shapes,
/// line layout, range marks or counters of a changed paragraph.
fn container(original: &[u8], copy: &[u8], a: &Doc, b: &Doc, moves: &Moves, out: &mut Vec<String>) -> Result<()> {
    let (x, y) = (Container::open(original)?, Container::open(copy)?);
    if entries(original)? != entries(copy)? {
        out.push("문서 묶음 속 파일 목록이나 속성이 바뀌었습니다".into());
        return Ok(());
    }
    let sections = x.section_paths();
    let (mut bx, mut by) = (Budget::default(), Budget::default());
    for (path, stored) in &x.streams {
        let section = sections.iter().position(|n| n == path);
        let changed = section.map(|s| moves.sections(a, s)).unwrap_or_default();
        if changed.is_empty() {
            if y.get(path) != Some(stored.as_slice()) {
                out.push(format!("{path}의 내용이 바뀌었습니다"));
            }
            continue;
        }
        let (p, q) = (x.unpack(path, &mut bx)?, y.unpack(path, &mut by)?);
        let (t, u) = (x.trailer(path, &mut Budget::default())?, y.trailer(path, &mut Budget::default())?);
        let sealed = t.starts_with(&seal(&p));
        if if sealed { !u.starts_with(&seal(&q)) || t[8..] != u[8..] } else { t != u } {
            out.push(format!("{path} 끝의 검사값이 맞지 않습니다"));
        }
        if bones(&p, a, &changed, moves)? != bones(&q, b, &changed, moves)? {
            out.push(format!("{path}에서 채운 글 말고 다른 것도 바뀌었습니다"));
        }
        let (r, s) = (hwp::records(&p)?, hwp::records(&q)?);
        for &para in &changed {
            let agrees = header_agrees(&q, &s, &b.paras[para]) && same_units(&p, &r, &q, &s, a, b, para, moves);
            if !agrees {
                out.push(format!("{}: 문단의 기록이 서로 맞지 않습니다", where_is(b, para)));
            }
        }
    }
    Ok(())
}

/// Folders and streams with their class ids, flags and times; sizes may change.
fn entries(bytes: &[u8]) -> Result<Vec<String>> {
    let file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| Error::broken(e.to_string()))?;
    let all = file.walk().map(|e| format!("{:?} {} {:?} {} {:?} {:?}", e.path(), e.is_stream(), e.clsid(), e.state_bits(), e.created(), e.modified()));
    Ok(all.collect())
}

fn bones(stream: &[u8], doc: &Doc, changed: &BTreeSet<ParaId>, moves: &Moves) -> Result<Vec<Vec<u8>>> {
    let recs = hwp::records(stream)?;
    let mut out: Vec<Option<Vec<u8>>> = recs.iter().map(|r| Some(stream[r.raw.clone()].to_vec())).collect();
    for &p in changed {
        let Source::Records { header, text, shapes, lines, ranges } = doc.paras[p].source else { continue };
        for k in [text, shapes, lines, ranges].into_iter().flatten() {
            out[k] = None; // compared item by item in `same_units`
        }
        let mut d = stream[recs[header].data.clone()].to_vec();
        let keep = hwp::u32_at(&d, 0) & 0x8000_0000;
        let mask = hwp::u32_at(&d, 4) & !(1 << 9 | 1 << 10 | 1 << 24 | 1 << 25 | 1 << 30 | 1 << 31);
        if d.len() >= 18 {
            d[..4].copy_from_slice(&keep.to_le_bytes());
            d[4..8].copy_from_slice(&mask.to_le_bytes());
            d[12..14].fill(0);
            d[16..18].fill(0);
        }
        out[header] = Some(d);
    }
    for f in moves.fields_in(doc, changed) {
        if let FieldMark::Record(k) = doc.fields[f].mark {
            let mut d = stream[recs[k].data.clone()].to_vec();
            if d.len() >= 8 {
                d[5] |= 0x80;
            }
            out[k] = Some(d);
        }
    }
    Ok(out.into_iter().flatten().collect())
}

/// Letters, tabs and controls nobody asked to change keep all their units, and range marks
/// (highlighter …) still cover the same items.
#[allow(clippy::too_many_arguments)]
fn same_units(p: &[u8], r: &[hwp::Rec], q: &[u8], s: &[hwp::Rec], a: &Doc, b: &Doc, para: ParaId, moves: &Moves) -> bool {
    let (x, y) = (&a.paras[para], &b.paras[para]);
    let (Source::Records { text: t, ranges: m, .. }, Source::Records { text: u, ranges: n, .. }) = (&x.source, &y.source) else { return false };
    let units = |stream: &[u8], recs: &[hwp::Rec], k: Option<usize>| k.map_or(vec![], |k| hwp::u16s(&stream[recs[k].data.clone()]));
    let (old, new) = (units(p, r, *t), units(q, s, *u));
    let kept = moves.untouched(para, x.items.len());
    if !kept.iter().all(|&(i, j)| old.get(x.items[i].at.clone()) == new.get(y.items[j].at.clone())) {
        return false;
    }
    let marks = |stream: &[u8], recs: &[hwp::Rec], k: Option<usize>| k.map_or(vec![], |k| hwp::u32s(&stream[recs[k].data.clone()]));
    let (old, new) = (marks(p, r, *m), marks(q, s, *n));
    let unit = |para: &Para, i: usize| para.items.get(i).map_or(para.items.last().map_or(0, |l| l.at.end), |i| i.at.start);
    old.len() == new.len()
        && old.chunks_exact(3).zip(new.chunks_exact(3)).all(|(o, n)| {
            o[2] == n[2]
                && (0..2).all(|k| {
                    // The item the mark's end stands at; in the middle of a replaced gap anything within will do.
                    let i = x.items.iter().position(|i| i.at.start as u32 >= o[k]).unwrap_or(x.items.len());
                    let (low, high) = (unit(y, moves.border(para, i, false)), unit(y, moves.border(para, i, true)));
                    let cut = moves.of(para).iter().find(|e| e.range.start < i && i < e.range.end);
                    let low = cut.map_or(low, |e| unit(y, moves.border(para, e.range.start, false)));
                    let high = cut.map_or(high, |e| unit(y, moves.border(para, e.range.end, true)));
                    let past = o[k] as usize > unit(x, x.items.len());
                    past || (low..=high).contains(&(n[k] as usize))
                })
        })
}

/// 한글 calls a file broken when a paragraph's counters and its records disagree.
fn header_agrees(stream: &[u8], recs: &[hwp::Rec], para: &Para) -> bool {
    let Source::Records { header, text, shapes, lines, ranges } = para.source else { return false };
    let d = &stream[recs[header].data.clone()];
    let len = |k: Option<usize>, unit: usize| k.map_or(0, |k| recs[k].data.len() / unit);
    let units = text.map_or(vec![13], |k| hwp::u16s(&stream[recs[k].data.clone()]));
    hwp::u32_at(d, 0) & 0x7fff_ffff == units.len() as u32
        && units.last() == Some(&13)
        && hwp::u16_at(d, 12) as usize == len(shapes, 8)
        && hwp::u16_at(d, 14) as usize == len(ranges, 12)
        && hwp::u16_at(d, 16) as usize == len(lines, 36)
        && recs[header + 1..].first().is_none_or(|r| text.is_none() || r.tag == tag::PARA_TEXT)
        && shapes.is_none_or(|k| hwp::u32_at(&stream[recs[k].data.clone()], 0) == 0)
}
