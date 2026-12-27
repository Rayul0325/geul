//! What a paragraph, a cell, a document is: words that two states of a document can be compared by.
//! Left out on purpose: internal numbers, stored line breaks, and everything computed from the rest.
use rhwp::model::control::Control;
use rhwp::model::document::Document;
use rhwp::model::paragraph::Paragraph;
use rhwp::model::shape::{Caption, CommonObjAttr, ShapeObject};
use rhwp::model::style::{Alignment, CharShape, FillType, HeadType, LineSpacingType, ParaShape, UnderlineType};
use rhwp::model::table::{Cell, Table};
use std::fmt::Write;

pub fn char_shape(doc: &Document, id: u32) -> Option<&CharShape> {
    doc.doc_info.char_shapes.get(id as usize)
}
pub fn para_shape(doc: &Document, id: u16) -> Option<&ParaShape> {
    doc.doc_info.para_shapes.get(id as usize)
}
pub fn font(doc: &Document, shape: &CharShape, lang: usize) -> String {
    doc.doc_info.font_faces.get(lang).and_then(|f| f.get(shape.font_ids[lang] as usize)).map_or(String::new(), |f| f.name.clone())
}
/// 0x00BBGGRR as `#rrggbb`.
pub fn color(c: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", c & 255, c >> 8 & 255, c >> 16 & 255)
}

/// The character shape at letter `i`.
pub fn shape_at(p: &Paragraph, i: usize) -> u32 {
    let unit = p.char_offsets.get(i).copied().unwrap_or(0);
    p.char_shapes.iter().rev().find(|r| r.start_pos <= unit).or(p.char_shapes.first()).map_or(0, |r| r.char_shape_id)
}

fn char_words(doc: &Document, id: u32) -> String {
    let Some(c) = char_shape(doc, id) else { return format!("?{id}") };
    let fonts: Vec<String> = (0..7).map(|l| font(doc, c, l)).collect();
    format!(
        "{fonts:?} {} {:?} {:?} {:?} {:?} b{} i{} u{:?} s{} sub{} sup{} o{} sh{} e{}{} {} {}",
        c.base_size, c.ratios, c.spacings, c.relative_sizes, c.char_offsets, c.bold, c.italic, c.underline_type, c.strikethrough,
        c.subscript, c.superscript, c.outline_type, c.shadow_type, c.emboss, c.engrave, color(c.text_color), color(c.shade_color),
    )
}
fn para_words(doc: &Document, id: u16) -> String {
    let Some(p) = para_shape(doc, id) else { return format!("?{id}") };
    format!(
        "{:?} {} {} {} {} {} {} {:?} {:?} {} n{} t{} k{} b{}",
        p.alignment, p.margin_left, p.margin_right, p.indent, p.spacing_before, p.spacing_after, p.line_spacing, p.line_spacing_type,
        p.head_type, p.para_level, p.numbering_id, p.tab_def_id, p.attr1 >> 16 & 15, border_words(doc, p.border_fill_id),
    )
}
/// Fill colour and the four borders of a cell.
fn border_words(doc: &Document, id: u16) -> String {
    match (id as usize).checked_sub(1).and_then(|i| doc.doc_info.border_fills.get(i)) {
        Some(b) => format!("{} {:?}", fill_color(doc, id).unwrap_or_default(), b.borders.iter().map(|l| (l.line_type as u8, l.width, l.color)).collect::<Vec<_>>()),
        None => "-".into(),
    }
}
pub fn fill_color(doc: &Document, border_fill: u16) -> Option<String> {
    let b = doc.doc_info.border_fills.get((border_fill as usize).checked_sub(1)?)?;
    (b.fill.fill_type == FillType::Solid).then(|| b.fill.solid.as_ref().filter(|s| s.background_color >> 24 == 0).map(|s| color(s.background_color)))?
}

/// Words, shapes and objects of one paragraph.
pub fn paragraph(doc: &Document, p: &Paragraph) -> String {
    let mut out = format!("{}\u{1}{}", words(p), para_words(doc, p.para_shape_id));
    let mut last = None;
    for i in 0..p.text.chars().count() {
        let id = shape_at(p, i);
        if last != Some(id) {
            let shape = char_words(doc, id);
            // two numbers for the same look are the same look
            if last.map(|l| char_words(doc, l)) != Some(shape.clone()) {
                let _ = write!(out, "\u{1}{i} {shape}");
            }
            last = Some(id);
        }
    }
    if p.text.is_empty() && p.controls.is_empty() {
        let _ = write!(out, "\u{1}빈 {}", char_words(doc, shape_at(p, 0)));
    }
    let style = doc.doc_info.styles.get(p.style_id as usize).map_or("", |s| &s.local_name);
    let _ = write!(out, "\u{1}{:?} f{:?} {style} {:?}", p.column_type as u8, p.field_ranges.iter().map(|f| (f.start_char_idx, f.end_char_idx)).collect::<Vec<_>>(), gaps(p));
    let mut seen: Vec<String> = Vec::new();
    for c in &p.controls {
        // One column is what a section has anyway; some files leave it unsaid, saving says it.
        if matches!(c, Control::ColumnDef(d) if d.column_count <= 1) {
            continue;
        }
        let words = control(doc, c);
        // The same page number asked for twice in one paragraph is saved once.
        if matches!(c, Control::PageNumberPos(_)) && seen.contains(&words) {
            continue;
        }
        out.push('\u{2}');
        out += &words;
        seen.push(words);
    }
    out
}
/// Where in the line the objects stand: letters before each jump in the count of units.
fn gaps(p: &Paragraph) -> Vec<(usize, u32)> {
    let mut at = p.char_offsets.first().copied().unwrap_or(0);
    let mut out = if at > 0 { vec![(0, at / 8)] } else { vec![] };
    for (i, (c, o)) in p.text.chars().zip(&p.char_offsets).enumerate() {
        if *o > at {
            out.push((i, (o - at) / 8));
        }
        at = o + if c == '\t' { 8 } else { c.len_utf16() as u32 };
    }
    // The single column that one file says and the other leaves unsaid stands at the front.
    let mut unsaid = p.controls.iter().filter(|c| matches!(c, Control::ColumnDef(d) if d.column_count <= 1)).count() as u32;
    for (_, n) in &mut out {
        let less = unsaid.min(*n);
        *n -= less;
        unsaid -= less;
    }
    out.retain(|(_, n)| *n > 0);
    out
}
fn place(c: &CommonObjAttr) -> String {
    let near = if c.treat_as_char { "글자처럼".into() } else { format!("{:?} {:?} {:?} {},{}", c.text_wrap, c.vert_rel_to, c.horz_rel_to, c.vertical_offset as i32, c.horizontal_offset as i32) };
    format!("{}×{} {near} {}", c.width, c.height, c.description)
}
fn caption(doc: &Document, c: &Option<Caption>) -> String {
    c.as_ref().map_or(String::new(), |c| format!(" 캡션[{}]", c.paragraphs.iter().map(|p| paragraph(doc, p)).collect::<Vec<_>>().join("\u{3}")))
}
fn shape(doc: &Document, s: &ShapeObject) -> String {
    let d = s.drawing();
    let text = d.and_then(|d| d.text_box.as_ref()).map_or(String::new(), |b| b.paragraphs.iter().map(|p| paragraph(doc, p)).collect::<Vec<_>>().join("\u{3}"));
    let inner = match s {
        ShapeObject::Group(g) => g.children.iter().map(|c| shape(doc, c)).collect::<Vec<_>>().join("+"),
        _ => String::new(),
    };
    format!("도형 {} {text} ({inner}){}", place(s.common()), d.map_or(String::new(), |d| caption(doc, &d.caption)))
}
/// The letters, without what the formats write differently.
pub fn words(p: &Paragraph) -> &str {
    p.text.trim_end_matches(['\r', '\n'])
}

pub fn control(doc: &Document, c: &Control) -> String {
    let paras = |all: &[Paragraph]| all.iter().map(|p| paragraph(doc, p)).collect::<Vec<_>>().join("\u{3}");
    match c {
        Control::Table(t) => table(doc, t),
        Control::Picture(p) => format!("그림 {} {:?} {:?}{}", place(&p.common), bin_size(doc, p.image_attr.bin_data_id), (p.crop.left, p.crop.top, p.crop.right, p.crop.bottom), caption(doc, &p.caption)),
        Control::Equation(e) => format!("수식 {} {}", e.script, e.font_size),
        Control::Header(h) => format!("머리말 {}", paras(&h.paragraphs)),
        Control::Footer(h) => format!("꼬리말 {}", paras(&h.paragraphs)),
        Control::Footnote(n) => format!("각주 {}", paras(&n.paragraphs)),
        Control::Endnote(n) => format!("미주 {}", paras(&n.paragraphs)),
        Control::Shape(s) => shape(doc, s),
        Control::HiddenComment(h) => format!("숨은 설명 {}", paras(&h.paragraphs)),
        Control::NewNumber(n) => format!("새 번호 {}", n.number),
        Control::Hyperlink(h) => format!("링크 {} {}", h.url, h.text),
        Control::ColumnDef(d) => format!("단 {} {}", d.column_count, d.spacing),
        Control::Bookmark(b) => format!("책갈피 {}", b.name),
        Control::Field(f) => format!("필드 {:?} {}", f.field_type, f.command),
        Control::PageNumberPos(n) => format!("쪽 번호 {} {}", n.position, n.format),
        other => kind(other).to_string(),
    }
}
/// How many bytes the picture has: enough to tell a lost or a swapped one.
fn bin_size(doc: &Document, id: u16) -> Option<usize> {
    let b = doc.bin_data_content.iter().find(|b| b.id == id)?;
    Some(b.data.len())
}
pub fn kind(c: &Control) -> &'static str {
    match c {
        Control::SectionDef(_) => "구역 설정",
        Control::ColumnDef(_) => "단 설정",
        Control::Table(_) => "표",
        Control::Shape(_) => "도형",
        Control::Picture(_) => "그림",
        Control::Header(_) => "머리말",
        Control::Footer(_) => "꼬리말",
        Control::Footnote(_) => "각주",
        Control::Endnote(_) => "미주",
        Control::AutoNumber(_) => "자동 번호",
        Control::NewNumber(_) => "새 번호",
        Control::PageNumberPos(_) => "쪽 번호",
        Control::Bookmark(_) => "책갈피",
        Control::Hyperlink(_) => "링크",
        Control::Equation(_) => "수식",
        Control::Field(_) => "누름틀이나 필드",
        Control::Form(_) => "양식 개체",
        Control::HiddenComment(_) => "숨은 설명",
        _ => "그 밖의 개체",
    }
}
pub fn table(doc: &Document, t: &Table) -> String {
    let mut out = format!("표 {}×{} {}", t.row_count, t.col_count, frame(doc, t));
    for c in &t.cells {
        let _ = write!(out, "\u{4}{},{}+{},{} w{} {}", c.row, c.col, c.row_span, c.col_span, c.width, cell(doc, c));
    }
    out
}
/// Colour, weight and size of a cell, in short.
pub fn cell_style(doc: &Document, c: &Cell) -> String {
    let mut out = Vec::new();
    if let Some(f) = fill_color(doc, c.border_fill_id).filter(|f| f != "#ffffff") {
        out.push(format!("바탕 {f}"));
    }
    if let Some(p) = c.paragraphs.iter().find(|p| !p.text.is_empty()).or(c.paragraphs.first())
        && let Some(s) = char_shape(doc, shape_at(p, 0))
    {
        out.push(format!("{}pt", s.base_size as f64 / 100.0));
        if s.bold {
            out.push("굵게".into());
        }
    }
    out.join(" ")
}
/// A paragraph without the cells of its tables.
pub fn around_tables(doc: &Document, p: &Paragraph) -> String {
    let mut out = format!("{} {}", words(p), para_words(doc, p.para_shape_id));
    for c in &p.controls {
        out.push('\u{2}');
        out += &if let Control::Table(t) = c { frame(doc, t) } else { control(doc, c) };
    }
    out
}
/// A table without its cells: what no change in a cell may touch.
pub fn frame(doc: &Document, t: &Table) -> String {
    let c = &t.common;
    let near = if c.treat_as_char { "글자처럼".into() } else { format!("{:?} {:?} {:?} {},{}", c.text_wrap, c.vert_rel_to, c.horz_rel_to, c.vertical_offset as i32, c.horizontal_offset as i32) };
    format!("폭{} {near} 머리행{} 나눔{:?} 간격{}{}", c.width, t.repeat_header, t.page_break, t.cell_spacing, caption(doc, &t.caption))
}
/// What is in a cell and how it looks, wherever the cell stands.
pub fn cell(doc: &Document, c: &Cell) -> String {
    let paras: Vec<String> = c.paragraphs.iter().map(|p| paragraph(doc, p)).collect();
    format!("{} {:?} {:?} {}\u{5}{}", border_words(doc, c.border_fill_id), c.vertical_align as u8, c.field_name, c.text_direction, paras.join("\u{5}"))
}
pub fn cell_text(c: &Cell) -> String {
    c.paragraphs.iter().map(words).collect::<Vec<_>>().join("\n")
}

/// The look of a paragraph for a reader: only what is out of the ordinary would need saying, but the
/// reader does not know what is ordinary here, so size, font and alignment are always said.
pub fn style(doc: &Document, p: &Paragraph) -> String {
    let mut out = Vec::new();
    if let Some(s) = doc.doc_info.styles.get(p.style_id as usize)
        && !s.local_name.is_empty()
        && s.local_name != "바탕글"
    {
        out.push(s.local_name.clone());
    }
    if let Some(s) = para_shape(doc, p.para_shape_id) {
        out.push(align_word(s.alignment).into());
        match s.line_spacing_type {
            LineSpacingType::Percent => out.push(format!("줄 간격 {}%", s.line_spacing)),
            _ => out.push(format!("줄 간격 고정({})", s.line_spacing)),
        }
        if s.head_type != HeadType::None {
            out.push("번호나 글머리표".into());
        }
    }
    let ids: Vec<u32> = (0..p.text.chars().count().max(1)).map(|i| shape_at(p, i)).collect();
    if let Some(c) = ids.first().and_then(|&id| char_shape(doc, id)) {
        out.push(format!("{} {}pt", font(doc, c, 0), c.base_size as f64 / 100.0));
        for (on, word) in [(c.bold, "굵게"), (c.italic, "기울임"), (c.underline_type != UnderlineType::None, "밑줄"), (c.strikethrough, "취소선")] {
            if on {
                out.push(word.into());
            }
        }
        if c.text_color & 0xff_ffff != 0 {
            out.push(color(c.text_color));
        }
    }
    if ids.iter().any(|i| *i != ids[0]) {
        out.push("모양이 중간에 바뀜".into());
    }
    out.join(", ")
}
pub fn align_word(a: Alignment) -> &'static str {
    match a {
        Alignment::Justify => "양쪽",
        Alignment::Left => "왼쪽",
        Alignment::Right => "오른쪽",
        Alignment::Center => "가운데",
        Alignment::Distribute => "배분",
        Alignment::Split => "나눔",
    }
}

/// Every text of body and cells, in order: to be held against another reader's.
pub fn texts(doc: &Document) -> Vec<String> {
    fn walk(all: &[Paragraph], out: &mut Vec<String>) {
        for p in all {
            out.push(p.text.chars().filter(|c| c.is_alphanumeric()).collect());
            for c in &p.controls {
                if let Control::Table(t) = c {
                    t.cells.iter().for_each(|c| walk(&c.paragraphs, out));
                }
            }
        }
    }
    let mut out = Vec::new();
    doc.sections.iter().for_each(|s| walk(&s.paragraphs, &mut out));
    out.retain(|t| !t.is_empty());
    out
}
