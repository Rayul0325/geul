//! The document as text, with a mark at every place where something could be written: `⟦s12⟧`.
//! A reader (an AI that also sees the pages) names the marks the form means; see `blank::spots`.
use crate::blank::{Blank, BlankKind, Target};
use crate::doc::*;
use std::collections::{HashMap, HashSet};

/// Everything inside the marks' lines was written by whoever made the document.
/// `hints`: marks that get a star, because the tool's own rules take them for blanks.
pub fn draw(doc: &Doc, spots: &[Blank], hints: &HashSet<String>) -> String {
    let mut by_para: HashMap<ParaId, Vec<&Blank>> = HashMap::new();
    for b in spots {
        by_para.entry(b.at.0).or_default().push(b);
    }
    let mut d = Drawing { doc, by_para, hints, out: String::new() };
    for (p, para) in doc.paras.iter().enumerate() {
        if para.home == Home::Body {
            d.line(p, 0, "");
        }
    }
    // Words outside the flow: a reader should know of them, though nothing is filled there.
    let mut last = None;
    for (p, para) in doc.paras.iter().enumerate() {
        let Home::Other { place, .. } = para.home else { continue };
        let tables = para.items.iter().any(|i| matches!(i.kind, Kind::Table(_)));
        if para.is_blank() || !tables && para.text().trim().is_empty() {
            continue;
        }
        if last != Some(place) {
            d.out += &format!("[{place} 안: 이 도구가 채우지 않는 자리]\n");
            last = Some(place);
        }
        d.line(p, 1, "");
    }
    d.out
}

struct Drawing<'a> {
    doc: &'a Doc,
    by_para: HashMap<ParaId, Vec<&'a Blank>>,
    hints: &'a HashSet<String>,
    out: String,
}

impl Drawing<'_> {
    fn line(&mut self, para: ParaId, depth: usize, front: &str) {
        let (text, tables) = self.text(para);
        if !text.trim().is_empty() || !front.is_empty() {
            self.out += &format!("{}{front}{}\n", "  ".repeat(depth), text.trim_end());
        }
        for t in tables {
            self.table(t, depth);
        }
    }

    fn table(&mut self, t: TableId, depth: usize) {
        let table = &self.doc.tables[t];
        let name = match table.top {
            Some(n) => format!("표 {n}"),
            None => "안쪽 표".to_string(),
        };
        self.out += &format!("{}[{name}: {}행 {}열]\n", "  ".repeat(depth), table.rows, table.cols);
        for (i, c) in table.cells.iter().enumerate() {
            if table.hidden(i) {
                continue;
            }
            let to = |from: u32, span: u32| if span > 1 { format!("{}~{}", from + 1, from + span) } else { format!("{}", from + 1) };
            let mut front = format!("{}행 {}열 | ", to(c.row, c.row_span), to(c.col, c.col_span));
            for &p in &c.paras {
                self.line(p, depth + 1, &front);
                front = "      | ".into();
                if self.doc.paras[p].is_blank() && !self.by_para.contains_key(&p) {
                    // more empty lines in the same cell say nothing new
                    let at = self.out.trim_end_matches('\n').rfind('\n').map_or(0, |i| i + 1);
                    if self.out[at..].trim() == "|" {
                        self.out.truncate(at);
                    }
                }
            }
        }
    }

    /// The words of a paragraph with their marks, and the tables that stand in it.
    fn text(&self, para: ParaId) -> (String, Vec<TableId>) {
        let items = &self.doc.paras[para].items;
        let letters = |r: std::ops::Range<usize>| items[r].iter().filter_map(Item::ch).collect::<String>();
        let mut marks: Vec<(usize, usize, String)> = Vec::new();
        for b in self.by_para.get(&para).into_iter().flatten() {
            let note = b.refused.as_ref().map_or(String::new(), |_| " 못 채움".to_string());
            let (from, to) = match &b.target {
                Target::Gap { range, .. } => (range.start, range.end),
                _ => (b.at.1.start, b.at.1.end),
            };
            let was = letters(from..to);
            let id = format!("{}{}", b.id, if self.hints.contains(&b.id) { "*" } else { "" });
            let mark = match &b.target {
                Target::Cell(_) => format!("⟦{id} {}{note}⟧", b.why),
                Target::Gap { .. } if b.why == "빈 줄" => format!("⟦{id} 빈 줄{note}⟧"),
                Target::Gap { .. } if b.why == "시각" => format!("⟦{id} 시각{note}⟧"),
                Target::Gap { .. } if b.why == "견본" => format!("⟦{id} 견본: {}{note}⟧", was.trim()),
                // how wide, so that a reader without a picture sees which gap is meant
                Target::Gap { .. } if to - from >= 5 => format!("⟦{id} {}칸{note}⟧", to - from),
                Target::Gap { .. } => format!("⟦{id}{note}⟧"),
                Target::Date { .. } => format!("⟦{id} 날짜: {}{note}⟧", was.trim()),
                Target::Field(_) => format!("⟦{id} 누름틀: {}{note}⟧", was.trim()),
                Target::Digits { .. } => format!("⟦{id} 한 글자씩: {was}{note}⟧"),
                Target::Sign => format!("{was}⟦{id} 도장·서명⟧"),
                Target::Box { .. } if b.kind == BlankKind::Box && was.trim().is_empty() => format!("⟦{id} 고르기⟧"),
                Target::Box { .. } => format!("{was}⟦{id} 고르기⟧"),
            };
            marks.push((from, to, mark));
        }
        marks.sort_by_key(|m| (m.0, m.1));
        let (mut out, mut tables, mut at) = (String::new(), Vec::new(), 0);
        let put = |out: &mut String, tables: &mut Vec<TableId>, i: usize| match &items[i].kind {
            Kind::Char('\n') => out.push_str(" ⏎ "),
            Kind::Char('\t') => out.push_str("  "),
            Kind::Char(c) if is_space(*c) => out.push(' '),
            Kind::Char(c) => out.push(*c),
            Kind::Table(t) => tables.push(*t),
            Kind::Object(n) if !matches!(n.as_str(), "secPr" | "secd" | "colPr" | "cold" | "header" | "footer" | "pageNum") => out.push_str("[그림이나 개체]"),
            _ => {}
        };
        for (from, to, mark) in marks {
            for i in at..from.max(at) {
                put(&mut out, &mut tables, i);
            }
            out += &mark;
            at = to.max(at);
        }
        for i in at..items.len() {
            put(&mut out, &mut tables, i);
        }
        (out, tables)
    }
}
