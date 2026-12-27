//! From "put this value in blank b3" to edits, or a refusal. Decides nothing on its own:
//! wrong file, wrong blank, unsure blank or impossible value = nothing is written.
use crate::blank::{Blank, BlankKind, Part, Style, Target, Tick, squeeze};
use crate::doc::*;
use crate::edit::Edit;
use crate::error::{Code, Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub id: String,
    /// The label that `blank.list` gave: proves the caller means this blank.
    pub label: String,
    pub value: String,
    /// The `place` that `blank.list` gave; needed when several blanks share a label.
    #[serde(default)]
    pub place: Option<String>,
    /// Printed words next to a place of the map that give way to the value: `위탁 연구명`.
    #[serde(default)]
    pub instead_of: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Filled {
    pub id: String,
    pub label: String,
    pub kind: BlankKind,
    pub value: String,
}

#[derive(Debug)]
pub struct Plan {
    pub edits: Vec<Edit>,
    /// For each edit, the entry of `filled` it belongs to.
    pub owner: Vec<usize>,
    pub filled: Vec<Filled>,
    pub warnings: Vec<String>,
}

/// Width in half-letters: Hangul and other wide letters count two.
pub fn width(s: &str) -> usize {
    s.chars().map(|c| if (c as u32) < 0x1100 || c == '\u{2007}' { 1 } else { 2 }).sum()
}

pub fn plan(doc: &Doc, blanks: &[Blank], sha256: &str, answers: &[Answer], unsure_ok: &[String]) -> Result<Plan> {
    if sha256 != doc.sha256 {
        return Err(Error::new(Code::Conflict, "파일이 목록을 만든 뒤에 바뀌었습니다. 빈칸 목록을 다시 받아 주세요"));
    }
    if answers.is_empty() {
        return Err(Error::new(Code::BadParams, "채울 값이 없습니다"));
    }
    let mut plan = Plan { edits: vec![], owner: vec![], filled: vec![], warnings: vec![] };
    let mut problems: Vec<(Code, String)> = Vec::new();
    let by_id: HashMap<&str, &Blank> = blanks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut labels: HashMap<String, usize> = HashMap::new();
    for b in blanks {
        *labels.entry(squeeze(&b.label)).or_default() += 1;
    }
    let mut seen = HashSet::new();
    for a in answers {
        if !seen.insert(&a.id) {
            problems.push((Code::BadParams, format!("{}: 같은 빈칸에 값이 둘입니다", a.id)));
            continue;
        }
        let Some(&b) = by_id.get(a.id.as_str()) else {
            problems.push((Code::NotFound, format!("{}: 없는 빈칸입니다", a.id)));
            continue;
        };
        if squeeze(&a.label) != squeeze(&b.label) {
            problems.push((Code::Conflict, format!("{}: 이름표가 다릅니다 (목록에는 「{}」)", a.id, b.label)));
            continue;
        }
        match &a.place {
            Some(p) if squeeze(p) != squeeze(&b.place) => {
                problems.push((Code::Conflict, format!("{}: 자리가 목록과 다릅니다", a.id)));
                continue;
            }
            None if labels[&squeeze(&b.label)] > 1 => {
                problems.push((Code::BadParams, format!("{} 「{}」: 이름표가 같은 빈칸이 여럿이라 목록의 place도 적어야 합니다", b.id, b.label)));
                continue;
            }
            _ => {}
        }
        if let Some(why) = &b.refused {
            problems.push((Code::Unsupported, format!("{} 「{}」: {why}", b.id, b.label)));
            continue;
        }
        if !b.sure && !unsure_ok.contains(&b.id) {
            problems.push((
                Code::BadParams,
                format!("{} 「{}」: 확실하지 않은 빈칸입니다({}). 사람에게 물은 뒤 unsure_ok에 넣어 주세요", b.id, b.label, b.why),
            ));
            continue;
        }
        match edits_for(doc, b, &a.value) {
            Ok(edits) if edits.is_empty() => problems.push((Code::BadParams, format!("{} 「{}」: 값이 비어 있습니다", b.id, b.label))),
            Ok(edits) => {
                plan.owner.extend(edits.iter().map(|_| plan.filled.len()));
                plan.edits.extend(edits);
                if let Some(w) = too_long(doc, b, &a.value) {
                    plan.warnings.push(w);
                }
                plan.filled.push(Filled { id: b.id.clone(), label: b.label.clone(), kind: b.kind, value: a.value.clone() });
            }
            Err(e) => problems.push((e.code, format!("{} 「{}」: {}", b.id, b.label, e.message_ko))),
        }
    }
    if let Some((code, _)) = problems.first() {
        return Err(Error::new(*code, "채우지 못하는 값이 있어 아무것도 저장하지 않았습니다")
            .with(problems.into_iter().map(|p| p.1).collect()));
    }
    Ok(plan)
}

fn bad(message: impl Into<String>) -> Error {
    Error::new(Code::BadParams, message)
}

fn one_line(value: &str) -> Result<&str> {
    if value.contains('\n') { Err(bad("여기에는 한 줄만 쓸 수 있습니다")) } else { Ok(value) }
}

/// The value in the middle of a gap `w` wide; never narrower than the value and, if there is
/// room at all, one space on each side.
fn centred(value: &str, w: usize, fill: char) -> String {
    let room = w.saturating_sub(width(value)).max(if w >= 3 && fill == ' ' { 2 } else { 0 });
    let left = room / 2;
    format!("{}{value}{}", fill.to_string().repeat(left), fill.to_string().repeat(room - left))
}

/// The longest stretch of one character shape inside a gap. Only that part is replaced, so the
/// rest of the gap keeps its look and nothing of the form's own formatting is lost.
fn one_shape(items: &[Item], range: &Range<usize>) -> Range<usize> {
    let mut best = range.start..range.start;
    let mut start = range.start;
    for i in range.clone() {
        if items[i].shape != items[start].shape {
            start = i;
        }
        if i + 1 - start > best.len() {
            best = start..i + 1;
        }
    }
    if range.is_empty() { range.clone() } else { best }
}

fn edits_for(doc: &Doc, b: &Blank, value: &str) -> Result<Vec<Edit>> {
    let value = value.replace("\r\n", "\n");
    let value = value.trim_matches(|c: char| c == '\n' || c == '\r');
    if squeeze(value).is_empty() {
        return Ok(vec![]);
    }
    let edit = |para: ParaId, range: Range<usize>, text: String| Edit { para, range, text, field: None };
    let wide = |para: ParaId, r: &Range<usize>| width(&doc.paras[para].items[r.clone()].iter().filter_map(Item::ch).collect::<String>());
    Ok(match &b.target {
        Target::Sign => return Err(Error::new(Code::Unsupported, "서명이나 도장 자리입니다")),
        Target::Field(f) => {
            let field = &doc.fields[*f];
            let (para, start) = field.start;
            let end = field.end.filter(|e| e.0 == para).ok_or_else(|| Error::new(Code::Unsupported, "여러 문단에 걸친 누름틀입니다"))?;
            vec![Edit { para, range: start + 1..end.1, text: one_line(value)?.to_string(), field: Some((*f, true)) }]
        }
        Target::Cell(para) => {
            // Spaces that only made the cell look right go away; section setup marks stay.
            let items = &doc.paras[*para].items;
            let first = items.iter().position(|i| i.ch().is_some()).unwrap_or(items.len());
            let last = (first..items.len()).take_while(|&i| items[i].ch().is_some()).last().map_or(first, |i| i + 1);
            vec![edit(*para, one_shape(items, &(first..last)), value.to_string())]
        }
        Target::Gap { para, range, style } => {
            let value = one_line(value)?;
            if *style == Style::Replace {
                // All of the printed letters go, whatever their shapes; the value looks like the first.
                let items = &doc.paras[*para].items;
                let mut out: Vec<Edit> = Vec::new();
                for i in range.clone() {
                    match out.last_mut() {
                        Some(e) if items[i].shape == items[e.range.start].shape => e.range.end = i + 1,
                        _ => out.push(edit(*para, i..i + 1, if out.is_empty() { value.to_string() } else { String::new() })),
                    }
                }
                return Ok(out);
            }
            let r = one_shape(&doc.paras[*para].items, range);
            let w = wide(*para, &r);
            let text = match style {
                Style::Middle => centred(value, w, ' '),
                Style::Underscore => centred(value, w, '_'),
                Style::After | Style::Replace => format!(" {value}"),
            };
            vec![edit(*para, r, text)]
        }
        Target::Digits { para, boxes } => {
            let letters: Vec<char> = one_line(value)?.chars().filter(|c| !matches!(c, '-' | '–') && !c.is_whitespace()).collect();
            if letters.len() != boxes.len() {
                return Err(bad(format!("네모가 {}개이니 글자도 {}개여야 합니다", boxes.len(), boxes.len())));
            }
            boxes.iter().zip(letters).map(|(&i, c)| edit(*para, i..i + 1, c.to_string())).collect()
        }
        Target::Date { para, parts } => {
            let (y, m, d) = parse_date(one_line(value)?)?;
            let mut out = Vec::new();
            for p in parts {
                let number = match p.part {
                    Part::Year => y,
                    Part::Month => m,
                    Part::Day => d,
                };
                let Some(gap) = &p.gap else {
                    // What the form has printed must be part of the asked date: `2025년`, `26년`.
                    let printed = p.printed.unwrap_or(0);
                    if printed != number && !(p.part == Part::Year && printed < 100 && printed == y % 100) {
                        return Err(bad(format!("양식에 이미 적힌 숫자({printed})와 다른 날짜입니다")));
                    }
                    continue;
                };
                let r = one_shape(&doc.paras[*para].items, gap);
                let (text, lead) = match p.printed {
                    Some(century) if century != y / 100 => {
                        return Err(bad(format!("양식에 적힌 「{century}」로 시작하는 연도가 아닙니다 ({y})")));
                    }
                    // `20  년` → `2026년`: glued to the digits, and to them only
                    Some(_) if r.start != gap.start => return Err(Error::new(Code::Unsupported, "연도 자리에서 서식이 바뀌어 채우지 않습니다")),
                    Some(_) => (format!("{:02}", y % 100), 0),
                    None => {
                        let text = number.to_string();
                        // Right against the letter that follows, as people type it.
                        let lead = r.len().saturating_sub(text.len()).max((p.part != Part::Year) as usize);
                        (text, lead)
                    }
                };
                out.push(edit(*para, r, format!("{}{text}", " ".repeat(lead))));
            }
            out
        }
        Target::Box { para, range, tick } => {
            let yes = ["v", "V", "√", "✓", "☑", "o", "O", "○", "예", "true", "선택", "체크", "1"].contains(&value.trim());
            if !yes {
                return Err(bad("네모에는 「선택」만 쓸 수 있습니다. 고르지 않을 네모는 빼 주세요"));
            }
            let r = one_shape(&doc.paras[*para].items, range);
            let text = match tick {
                Tick::Square => "☑".into(),
                Tick::Bracket => centred("√", r.len(), ' '),
                Tick::Paren => centred("○", r.len(), ' '),
            };
            vec![edit(*para, r, text)]
        }
    })
}

/// `2026-12-25`, `2026.12.25`, `2026년 12월 25일`
fn parse_date(s: &str) -> Result<(u32, u32, u32)> {
    let parts: Vec<u32> = s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map_while(|p| p.parse().ok()).collect();
    let other = s.chars().any(|c| !(c.is_ascii_digit() || c.is_whitespace() || "-./년월일".contains(c)));
    match parts[..] {
        [y, m, d] if !other && (1900..=2200).contains(&y) && (1..=12).contains(&m) => {
            let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
            let days = [31, 28 + leap as u32, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1];
            if (1..=days).contains(&d) { Ok((y, m, d)) } else { Err(bad("달력에 없는 날짜입니다")) }
        }
        _ => Err(bad("날짜는 2026-12-25처럼 적어 주세요")),
    }
}

/// A rough guess before the engine lays the page out.
fn too_long(doc: &Doc, b: &Blank, value: &str) -> Option<String> {
    let Target::Cell(para) = b.target else { return None };
    let p = &doc.paras[para];
    let size = p.shape.and_then(|s| doc.shapes.get(s as usize)).map_or(1000, |s| s.size).clamp(100, 100_000) as u64;
    let Home::Cell { table, cell } = p.home else { return None };
    let c = &doc.tables[table].cells[cell];
    let per_line = (c.width.saturating_sub(282) as u64 * 2 / size).max(1) as usize;
    let need: usize = value.split('\n').map(|l| width(l).div_ceil(per_line).max(1)).sum();
    let room = (c.height.saturating_sub(282) as u64 / (size * 13 / 10)).max(1) as usize;
    (need > room).then(|| format!("{} 「{}」: 글이 칸보다 길어 칸이 늘어날 수 있습니다 (약 {need}줄, 자리는 {room}줄)", b.id, b.label))
}
