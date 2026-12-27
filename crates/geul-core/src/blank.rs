//! Finds the places a form wants somebody to write in.
//!
//! `sure`: the person who hands the form in writes here. Not sure: officials, stamps, places
//! without a name — an agent asks before it fills those.
//!
//! Four principles carry the rules below:
//! 1. A cell is a blank only if lines enclose it, counting the lines its neighbours draw.
//! 2. A name comes from the cell that touches it or from a heading in line with it.
//! 3. A box is a choice when other boxes stand with it; alone in front of a line it is a bullet.
//! 4. Who writes: words such as 심사 or 확인 mean another person, unless the title says that the
//!    whole form is theirs.
use crate::doc::*;
use serde::Serialize;
use std::cell::OnceCell;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BlankKind {
    /// Click-here field (누름틀).
    Field,
    /// Empty table cell.
    Cell,
    /// Gap inside a line: `(    )`, `____`, `이름:`, `□□□-□□`.
    Inline,
    /// `  년  월  일`, `20  .  .  .`
    Date,
    /// `□`, `[  ]`, `(  )` to tick
    Box,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Year,
    Month,
    Day,
}

/// One part of a date line.
#[derive(Debug, Clone, PartialEq)]
pub struct DatePart {
    pub part: Part,
    /// Spaces to fill, or `None` when the number is printed.
    pub gap: Option<Range<usize>>,
    /// The digits already there: a whole number, or with a gap the century (`20  년`).
    pub printed: Option<u32>,
}

/// Far more than any form has.
pub const MAX_BLANKS: usize = 200_000;

/// Marks and invisible letters between two things a reader sees side by side.
fn unseen(c: char) -> bool {
    c == '\0' || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{ad}')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// `□` → `☑`
    Square,
    /// `[  ]` → `[√ ]`
    Bracket,
    /// `(  )` → `( ○ )`
    Paren,
}

/// How the gap looks, which decides how a value is put in.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Field(FieldId),
    Cell(ParaId),
    /// Spaces (or underscores) to replace.
    Gap { para: ParaId, range: Range<usize>, style: Style },
    Date { para: ParaId, parts: Vec<DatePart> },
    Box { para: ParaId, range: Range<usize>, tick: Tick },
    /// One small box per letter: `□□□-□□`.
    Digits { para: ParaId, boxes: Vec<usize> },
    /// A place to sign or stamp: shown, never filled.
    Sign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Between brackets or before other words: value in the middle, the width stays.
    Middle,
    /// After `이름:`: one space, then the value.
    After,
    Underscore,
    /// Printed letters that stand for the value give way to it: `000,000`, `20××`, `  :  `.
    Replace,
}

#[derive(Debug, Clone, Serialize)]
pub struct Blank {
    /// `b1`, `b2` … in reading order; good only together with the file's sha256.
    pub id: String,
    pub kind: BlankKind,
    pub label: String,
    /// Where it stands, unlike any other blank of the file.
    pub place: String,
    pub sure: bool,
    /// Why it counts as a blank, or why it is not sure (Korean).
    pub why: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<CellPlace>,
    /// Words right before and after the gap.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// Set when this tool will not fill it, with the reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    #[serde(skip)]
    pub target: Target,
    /// Paragraph and items the blank takes up.
    #[serde(skip)]
    pub at: (ParaId, Range<usize>),
}

/// Same numbers as `rhwp export-tables`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CellPlace {
    /// Number of the table in the body (the outermost one).
    pub table: usize,
    /// Way to an inner table, empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub row: u32,
    pub col: u32,
}

const SIGN: [&str; 15] = [
    "(서명 또는 인)", "(서명또는 인)", "(서명 또는 날인)", "(서명 및 인)", "(서명/인)", "(서명)", "(인)", "( 인 )", "(날인)",
    "(Signature)", "㊞", "\u{f012b}", "\u{f00e1}", "(직인)", "(도장)",
];
/// Words that point to somebody other than the one who hands the form in.
const OTHERS: [&str; 23] = [
    "접수", "결재", "담당", "확인", "검토", "승인", "처리", "심사", "평가", "채점", "교사", "선생님", "비고", "수수료", "직인",
    "관인", "날인", "계인", "서명", "허가", "official", "signature",
    // a photo is pasted, not written
    "사진",
];
const UNITS: [&str; 24] = [
    "학년", "반", "번", "호", "원", "명", "세", "개", "회", "쪽", "시", "분", "점", "년", "월", "일", "권", "급", "급수", "요일",
    "차", "건", "%", "cm",
];
pub(crate) const BOXES: [char; 8] = ['□', '☐', '◻', '▢', '❏', '❑', '⬜', '\u{f06f}'];
/// Words that ask the reader to choose.
const CHOOSE: [&str; 12] = ["표시", "선택", "고르", "골라", "체크", "해당", "√", "✓", "∨", "○표", "V표", "?"];

pub fn squeeze(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || is_space(c)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// `성    명` → `성명`; words of more than one letter keep their space.
fn tidy(s: &str) -> String {
    let s = squeeze(s);
    let spaced = s.split(' ').all(|w| w.chars().count() == 1);
    let s = if spaced { s.replace(' ', "") } else { s };
    let edge = |c: char| matches!(c, ':' | '：' | '*' | '※' | '·' | 'ㆍ' | '-' | '○' | '•' | '“' | '"' | '|' | ' ' | '◦' | '∘');
    let mut s = s.trim_matches(edge);
    if s.starts_with(['(', '〔', '[']) && !s.contains([')', '〕', ']']) || s.starts_with([')', '〕', ']']) {
        s = s[s.chars().next().map_or(0, char::len_utf8)..].trim_start();
    }
    if s.ends_with(['(', '〔', '[']) {
        s = s[..s.len() - s.chars().next_back().map_or(0, char::len_utf8)].trim_end();
    }
    s.to_string()
}

const LONGEST: usize = 40;

/// Label from the words before a gap: the end of a long sentence says more.
fn tail(s: &str) -> String {
    let s = tidy(s);
    let n = s.chars().count();
    if n > LONGEST { s.chars().skip(n - LONGEST).collect::<String>().trim().to_string() } else { s }
}

/// Label from another cell or line: its beginning says more.
fn head(s: &str) -> String {
    let s = tidy(s);
    if s.chars().count() > LONGEST { s.chars().take(LONGEST).collect::<String>().trim().to_string() } else { s }
}

fn has_words(s: &str) -> bool {
    s.chars().any(|c| c.is_alphanumeric())
}

fn ends_with(ch: &[char], what: &str) -> bool {
    let n = what.chars().count();
    ch.len() >= n && ch[ch.len() - n..].iter().copied().eq(what.chars())
}

/// Is there a number in front of `start` that reads as part of what begins there?
/// `printed`: digits begin there. `dotted`: the sign between the parts of the date.
pub(crate) fn touching_number(ch: &[char], start: usize, printed: bool, dotted: Option<char>) -> bool {
    let mut k = start;
    while k > 0 && unseen(ch[k - 1]) {
        k -= 1;
    }
    if printed {
        return k > 0 && ch[k - 1].is_numeric(); // more digits of the same number
    }
    // The way back to the number: spaces and signs only.
    let (mut spaces, mut signs) = (0, Vec::new());
    while k > 0 && !ch[k - 1].is_alphanumeric() && ch[k - 1] != '\n' && signs.len() < 4 {
        k -= 1;
        if is_space(ch[k]) {
            spaces += 1;
        } else if !unseen(ch[k]) {
            signs.push(ch[k]);
        }
    }
    let gap = spaces + ch[start..].iter().take_while(|c| is_space(**c)).count();
    let back = || ch[..k].iter().rev().copied().filter(|c| !unseen(*c));
    let mut number: Vec<char> = back().take_while(|c| c.is_numeric()).take(5).collect();
    number.reverse();
    match number[..] {
        // `이천이십오  년`, `二〇二五  년`
        [] => {
            let word: Vec<char> = back().take_while(|c| c.is_alphanumeric()).take(8).collect();
            gap < 5 && word.len() >= 3 && word.iter().all(|c| "영공일이삼사오육칠팔구십백천〇零一二三四五六七八九十百千".contains(*c))
        }
        [first] | [first, _] => {
            let short_year = number[..] == ['1', '9'] || number.len() == 2 && first == '2';
            let circled = matches!(first, '①'..='⒛' | '❶'..='➓' | 'Ⅰ'..='ⅿ');
            let sign = signs.last().copied();
            let item = circled || sign != dotted && sign.is_some_and(|c| matches!(c, '.' | ')' | ']' | '）' | '〕' | '>'));
            gap < 5 && (!item || short_year)
        }
        [_, _, _, _] => true, // a year, however far away
        _ => gap < 5,
    }
}

// ---------------------------------------------------------------- what the document says at large

/// What every cell of a table says, worked out once.
struct Facts {
    label: Vec<Option<String>>,
    blank: Vec<bool>,
    /// Lines enclose the cell on all four sides (an open side at the table's edge is fine).
    boxed: Vec<bool>,
    /// On how many sides there is a line at all.
    sides: Vec<u8>,
    row_has_words: Vec<bool>,
    /// Ends with a colon; holds a box.
    colon: Vec<bool>,
    boxes: Vec<bool>,
    path: String,
    /// Every cell is blank.
    empty: bool,
}

struct Whole<'d> {
    doc: &'d Doc,
    facts: Vec<Facts>,
    /// Words of OTHERS that the title uses: there they are the form's own subject.
    own: Vec<&'static str>,
}

fn table_facts(doc: &Doc, t: TableId) -> Facts {
    let table = &doc.tables[t];
    let border = |i: usize| doc.borders.get(table.cells[i].border_fill as usize).copied().unwrap_or_default();
    let mut f = Facts {
        label: vec![],
        blank: vec![],
        boxed: vec![],
        sides: vec![],
        row_has_words: vec![false; table.rows as usize],
        colon: vec![],
        boxes: vec![],
        path: doc.table_path(t),
        empty: true,
    };
    for (i, c) in table.cells.iter().enumerate() {
        let text = doc.cell_text(t, i);
        let short = squeeze(&text);
        let sign = short.chars().count() < 16 && SIGN.iter().any(|s| short.ends_with(s));
        let words = has_words(&text);
        f.colon.push(text.trim_end().ends_with([':', '：']));
        f.boxes.push(text.contains(BOXES));
        if words
            && c.row_span == 1
            && let Some(r) = f.row_has_words.get_mut(c.row as usize)
        {
            *r = true;
        }
        f.label.push((words && !sign).then(|| head(&text)));
        f.blank.push(doc.cell_is_blank(t, i));
        f.empty &= f.blank[i];

        let (own, bottom, right) = (border(i), c.row.saturating_add(c.row_span), c.col.saturating_add(c.col_span));
        let rows = c.row..bottom.min(table.rows);
        let cols = c.col..right.min(table.cols);
        let beside = |col: u32, side: fn(Border) -> bool| rows.clone().any(|r| table.covering(r, col).is_some_and(|k| side(border(k))));
        let over = |row: u32, side: fn(Border) -> bool| cols.clone().any(|k| table.covering(row, k).is_some_and(|k| side(border(k))));
        let left = own.left || c.col == 0 || beside(c.col - 1, |b| b.right);
        let right = own.right || right >= table.cols || beside(right, |b| b.left);
        let top = own.top || c.row > 0 && over(c.row - 1, |b| b.bottom);
        let bottom = own.bottom || bottom < table.rows && over(bottom, |b| b.top);
        f.boxed.push(left && right && top && bottom);
        f.sides.push(left as u8 + right as u8 + top as u8 + bottom as u8);
    }
    f
}

impl<'d> Whole<'d> {
    fn new(doc: &'d Doc) -> Self {
        let facts: Vec<Facts> = (0..doc.tables.len()).map(|t| table_facts(doc, t)).collect();
        // The title: the first lines with words, up to the first gap to fill.
        let title: Vec<String> = doc
            .paras
            .iter()
            .take(200)
            .map(|p| squeeze(&p.text()).replace(' ', ""))
            .filter(|t| has_words(t))
            .take(4)
            .take_while(|t| t.chars().count() <= 50 && !t.contains([':', '：']))
            .collect();
        let own = OTHERS.into_iter().filter(|w| title.iter().any(|t| t.contains(w))).collect();
        Whole { doc, facts, own }
    }

    /// Somebody else writes under this name.
    fn others(&self, label: &str) -> bool {
        let l = label.to_lowercase();
        OTHERS.iter().any(|w| l.contains(w) && !self.own.contains(w))
    }

    fn cell_of(&self, para: ParaId) -> Option<(TableId, usize)> {
        match self.doc.paras[para].home {
            Home::Cell { table, cell } => Some((table, cell)),
            _ => None,
        }
    }

    /// Paragraphs around one, in the same cell or in the body, nearest first, a few of them.
    fn siblings(&self, para: ParaId, back: bool) -> Vec<ParaId> {
        const FEW: usize = 20;
        let doc = self.doc;
        if let Some((table, cell)) = self.cell_of(para) {
            let all = &doc.tables[table].cells[cell].paras;
            let at = all.binary_search(&para).unwrap_or(0);
            return if back { all[..at].iter().rev().take(FEW).copied().collect() } else { all[(at + 1).min(all.len())..].iter().take(FEW).copied().collect() };
        }
        let same = |p: &ParaId| doc.paras[*p].home == doc.paras[para].home;
        if back {
            (para.saturating_sub(400)..para).rev().filter(same).take(FEW).collect()
        } else {
            (para + 1..doc.paras.len().min(para + 400)).filter(same).take(FEW).collect()
        }
    }

    /// The first words of a paragraph.
    fn start_of(&self, para: ParaId) -> String {
        squeeze(&self.doc.paras[para].items.iter().take(300).filter_map(Item::ch).collect::<String>())
    }

    fn line_above(&self, para: ParaId) -> String {
        let near = self.siblings(para, true).into_iter().map(|p| self.doc.words(p)).find(|t| has_words(t));
        near.map_or(String::new(), |t| head(&t))
    }

    /// An empty line right under one with words.
    fn first_empty_line(&self, para: ParaId) -> bool {
        self.siblings(para, true).first().is_some_and(|&p| !self.doc.paras[p].is_blank())
    }

    fn place(&self, para: ParaId) -> Option<CellPlace> {
        let (table, cell) = self.cell_of(para)?;
        let c = &self.doc.tables[table].cells[cell];
        let mut outer = table;
        while let Some((t, _)) = self.cell_of(self.doc.tables[outer].para) {
            outer = t;
        }
        Some(CellPlace { table: self.doc.tables[outer].top.unwrap_or(0), path: self.facts[table].path.clone(), row: c.row, col: c.col })
    }
}

/// Letters that only show what belongs there: `000,000`, `20××.×.∼20××.×.`, `○○`, a lone `0` before
/// a unit. Never a real number: with any digit but 0, only behind a `20` or `19` that `×` follow.
pub fn stand_ins(ch: &[char]) -> Vec<Range<usize>> {
    let holder = |c: char| matches!(c, '×' | 'ㅇ' | '○' | '◯' | '〇');
    let part = |c: char| c.is_ascii_digit() || holder(c) || matches!(c, ',' | '.');
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < ch.len() {
        // `×0명`, `월단가)×12`: a sign of multiplication
        let times = |k: usize| ch[k] == '×' && ch.get(k + 1).is_some_and(|c| c.is_ascii_digit()) && (k == 0 || !holder(ch[k - 1]) && ch[k - 1] != '.');
        if !part(ch[i]) || times(i) {
            i += 1;
            continue;
        }
        let end = (i..ch.len()).find(|&k| !part(ch[k]) || times(k)).unwrap_or(ch.len());
        let (mut s, mut e) = (i, end);
        while s < e && matches!(ch[s], ',' | '.') {
            s += 1;
        }
        while e > s && matches!(ch[e - 1], ',' | '.') {
            e -= 1;
        }
        i = end;
        let run = &ch[s..e];
        let holders = run.iter().filter(|c| holder(**c)).count();
        let zeros = run.iter().filter(|c| **c == '0').count();
        let digits = run.iter().filter(|c| c.is_ascii_digit()).count();
        let century = matches!(run, ['2', '0', h, ..] | ['1', '9', h, ..] if holder(*h)) && digits == 2;
        let letters = holders >= 2 && (digits == 0 || century);
        let number = holders == 0 && zeros == digits && zeros >= 2 && !run.contains(&'.');
        let lone = run == ['0'] && (s == 0 || !ch[s - 1].is_alphanumeric()) && ch.get(e).is_some_and(|c| "명월년회건원개일식".contains(*c));
        // `010-0000-1234`, `10:00`: a telephone number, a time
        let link = |c: Option<&char>| matches!(c, Some('-' | ':'));
        let linked = s > 1 && link(ch.get(s - 1)) && ch[s - 2].is_ascii_digit() || link(ch.get(e)) && ch.get(e + 1).is_some_and(char::is_ascii_digit);
        if letters || !linked && (number || lone) {
            // `20××.×.∼20××.×.`: one period
            let joined = out.last().is_some_and(|l| {
                let between = &ch[l.end..s];
                between.iter().any(|c| matches!(c, '~' | '∼' | '～')) && between.iter().all(|c| is_space(*c) || matches!(c, '.' | '~' | '∼' | '～'))
            });
            match out.last_mut() {
                Some(l) if joined => l.end = e,
                _ => out.push(s..e),
            }
        }
    }
    out
}

/// What undo may put back: nothing but spaces, lines, boxes, the colon of a time, or stand-ins.
pub fn empties(text: &str) -> bool {
    let ch: Vec<char> = text.chars().collect();
    let left = |r: &[Range<usize>]| ch.iter().enumerate().filter(|(i, _)| !r.iter().any(|x| x.contains(i))).all(|(_, c)| is_space(*c) || matches!(c, '_' | '＿' | '\t' | '\n') || BOXES.contains(c));
    left(&stand_ins(&ch)) || ch.iter().all(|c| is_space(*c) || *c == ':')
}

/// The blanks as this tool's own rules see them.
pub fn find(doc: &Doc) -> Vec<Blank> {
    scan(doc, false)
}

/// Every place where something could be written, judged by nobody: for a reader who looks at the
/// page and says which of them the form means. Ids `s1`, `s2` …; see `map::draw`.
pub fn spots(doc: &Doc) -> Vec<Blank> {
    scan(doc, true)
}

/// Which of the spots the tool's own rules take for a blank: a hint, no more.
pub fn hinted(spots: &[Blank], blanks: &[Blank]) -> std::collections::HashSet<String> {
    let place = |b: &Blank| match &b.target {
        Target::Gap { para, range, .. } => (*para, range.start, range.end),
        _ => (b.at.0, b.at.1.start, b.at.1.end),
    };
    let sure: std::collections::HashSet<_> = blanks.iter().filter(|b| b.sure).map(place).collect();
    spots.iter().filter(|s| sure.contains(&place(s))).map(|s| s.id.clone()).collect()
}

fn scan(doc: &Doc, all: bool) -> Vec<Blank> {
    let whole = Whole::new(doc);
    let mut out: Vec<Blank> = Vec::new();
    for (p, para) in doc.paras.iter().enumerate() {
        let mut here = Vec::new();
        if let Some((table, cell)) = whole.cell_of(p) {
            if doc.tables[table].hidden(cell) {
                continue; // under a merge: nobody can see it
            }
            if whole.facts[table].blank[cell] {
                if doc.tables[table].cells[cell].paras.first() == Some(&p) {
                    here.extend(if all { any_cell(&whole, table, cell, p) } else { blank_cell(&whole, table, cell, p) });
                }
                // An empty cell has no gaps of its own.
                if here.is_empty() {
                    continue;
                }
            }
        }
        if here.is_empty() && !para.items.is_empty() {
            Line::new(&whole, p, all).scan(&mut here);
        }
        if all && here.is_empty() && para.is_blank() && whole.first_empty_line(p) {
            let target = Target::Gap { para: p, range: 0..para.items.len(), style: Style::After };
            if para.items.iter().all(|i| i.ch().is_some()) {
                here.push(new_blank(BlankKind::Inline, whole.line_above(p), true, "빈 줄", target, (p, 0..para.items.len())));
            }
        }
        if here.is_empty() {
            continue;
        }
        if out.len() >= MAX_BLANKS {
            break;
        }
        let outside = doc.outside_body(p);
        for mut b in here {
            b.cell = whole.place(p);
            b.place = match &b.cell {
                Some(c) => {
                    let table = if c.path.is_empty() { format!("표 {}", c.table) } else { format!("표 {} 안쪽 ({})", c.table, c.path) };
                    let base = format!("{table}, {}행 {}열", c.row + 1, c.col + 1);
                    if b.kind == BlankKind::Cell { base } else { format!("{base}, 문단 {p}의 {}번째 글자", b.at.1.start + 1) }
                }
                None => format!("문단 {p}의 {}번째 글자", b.at.1.start + 1),
            };
            if let Some(place) = outside {
                b.refused.get_or_insert(format!("{place} 안은 아직 채우지 않습니다"));
            }
            if para.twin {
                b.refused = Some("같은 글이 두 가지로 적힌 자리라 채우지 않습니다".into());
            }
            if let Some(why) = &doc.locked {
                b.refused = Some(why.clone());
            }
            if all && b.refused.is_none() {
                // Who writes is for the reader to say; only what is plainly an office's place is asked back.
                let short = b.label.chars().count() <= 12;
                b.sure = !(short && ["결재", "접수", "승인", "직인", "관인", "심사", "채점"].iter().any(|w| b.label.contains(w) && !whole.own.contains(w)));
            }
            b.id = format!("{}{}", if all { 's' } else { 'b' }, out.len() + 1);
            out.push(b);
        }
    }
    out
}

// ---------------------------------------------------------------- cells

#[derive(Default)]
struct Names {
    /// Touches this cell on the left.
    beside: Option<String>,
    /// First words to the left, over cells that are blanks themselves.
    row: Option<String>,
    /// Heading in line above, over blanks and data.
    column: Option<String>,
}

fn is_data(label: &str) -> bool {
    label.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn names(w: &Whole, table: TableId, cell: usize) -> Names {
    let (t, f) = (&w.doc.tables[table], &w.facts[table]);
    let c = &t.cells[cell];
    let mut n = Names::default();
    let mut col = c.col.min(t.cols);
    let mut first = true;
    while col > 0 {
        let Some(i) = t.covering(c.row, col - 1) else { break };
        if !f.blank[i] {
            if first {
                n.beside = f.label[i].clone();
            }
            n.row = f.label[i].clone();
            break;
        }
        if !f.boxed[i] {
            break; // a space between things: what stands behind it is something else
        }
        first = false;
        col = t.cells[i].col.min(col - 1);
    }
    let right = c.col.saturating_add(c.col_span);
    let whole_row = |i: usize| t.cols > 1 && t.cells[i].col_span >= t.cols;
    let mut row = c.row.min(t.rows);
    while row > 0 {
        let Some(i) = t.covering(row - 1, c.col) else { break };
        let h = &t.cells[i];
        let in_line = h.col <= c.col && h.col.saturating_add(h.col_span) >= right;
        if !f.blank[i] {
            // A title over the whole table names nothing below it, except another whole row.
            if in_line && (!whole_row(i) || whole_row(cell)) {
                n.column = f.label[i].clone();
            }
            break;
        }
        if !f.boxed[i] || !in_line {
            break;
        }
        row = h.row.min(row - 1);
    }
    n
}

fn new_blank(kind: BlankKind, label: String, sure: bool, why: &str, target: Target, at: (ParaId, Range<usize>)) -> Blank {
    Blank {
        id: String::new(),
        kind,
        label,
        place: String::new(),
        sure,
        why: why.into(),
        cell: None,
        before: String::new(),
        after: String::new(),
        refused: None,
        target,
        at,
    }
}

/// Any empty cell that can be seen, with whatever name the rules find for it.
fn any_cell(w: &Whole, table: TableId, cell: usize, para: ParaId) -> Option<Blank> {
    let c = &w.doc.tables[table].cells[cell];
    let n = names(w, table, cell);
    let label = [n.beside.or(n.row), n.column].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let crossed = w.doc.borders.get(c.border_fill as usize).is_some_and(|b| b.crossed);
    // What a reader without a picture cannot see.
    let letter = w.doc.paras[para].shape.and_then(|s| w.doc.shapes.get(s as usize)).map_or(1000, |s| s.size).clamp(500, 5000);
    let thin = c.width > 0 && c.width < letter * 3 / 2 || c.height > 0 && c.height < letter * 7 / 10 && !w.facts[table].row_has_words.get(c.row as usize).is_some_and(|r| *r);
    let mut why = if crossed { "대각선으로 지운 칸" } else { "빈 칸" }.to_string();
    if w.facts[table].sides[cell] < 2 {
        why += ", 둘레 선 없음";
    }
    if thin {
        why += ", 아주 좁음";
    }
    let mut b = new_blank(BlankKind::Cell, label, true, &why, Target::Cell(para), (para, 0..w.doc.paras[para].items.len()));
    b.refused = if c.locked { Some("작성자가 잠근 칸입니다".into()) } else { crossed.then(|| "대각선으로 지운 칸입니다".into()) };
    Some(b)
}

fn blank_cell(w: &Whole, table: TableId, cell: usize, para: ParaId) -> Option<Blank> {
    let doc = w.doc;
    let (t, f) = (&doc.tables[table], &w.facts[table]);
    let c = &t.cells[cell];
    let style = doc.borders.get(c.border_fill as usize).copied().unwrap_or_default();
    let letter = doc.paras[para].shape.and_then(|s| doc.shapes.get(s as usize)).map_or(1000, |s| s.size).clamp(500, 5000);
    if style.crossed {
        return None; // struck out with a diagonal line
    }
    // Stored heights are minimums: a thin cell is a thin row only if nothing in the row has words.
    if c.height > 0 && c.height < (letter * 7 / 10).max(500) && f.row_has_words.get(c.row as usize) != Some(&true) {
        return None;
    }
    if c.width > 0 && c.width < letter {
        return None; // no letter fits
    }
    let at = (para, 0..doc.paras[para].items.len());
    let make = |label: String, sure: bool, why: &str| {
        let mut b = new_blank(BlankKind::Cell, label, sure, why, Target::Cell(para), at.clone());
        b.refused = c.locked.then(|| "작성자가 잠근 칸입니다".to_string());
        Some(b)
    };
    // Ruled lines to write on: a table of one column with nothing in it.
    if t.cols == 1 && f.empty && (f.boxed[cell] || style.bottom) && t.cells.len() <= 60 {
        if t.cells.len() == 1 && c.height > 0 && c.height < letter * 3 / 2 {
            return None; // a coloured strip
        }
        let label = w.line_above(t.para);
        let label = if t.cells.len() > 1 && has_words(&label) { format!("{label} {}번째 줄", cell + 1) } else { label };
        let sure = has_words(&label) && !w.others(&label);
        return make(label, sure, if t.cells.len() == 1 { "빈 상자" } else { "글을 쓰는 줄" });
    }
    let named = c.col > 0 && t.covering(c.row, c.col - 1).is_some_and(|i| f.colon[i]);
    if !f.boxed[cell] && !named {
        return None;
    }
    let whole_row = t.cols > 1 && c.col_span >= t.cols;
    if whole_row && c.height > 0 && c.height < letter * 3 / 2 {
        return None;
    }
    let n = names(w, table, cell);
    let label = match (&n.beside, &n.row, &n.column) {
        // `50 | 1회`: a row of data, named by both headings
        (Some(l), _, Some(h)) if is_data(l) || c.row > 0 && first_row(t, cell, &n, f) => format!("{l} {h}"),
        (Some(l), _, _) => l.clone(),
        (None, Some(l), Some(h)) => format!("{l} {h}"),
        (None, _, Some(h)) => h.clone(),
        (None, Some(l), None) => l.clone(),
        (None, None, None) => String::new(),
    };
    if !label.is_empty() {
        let other = [&n.beside, &n.row, &n.column].into_iter().flatten().any(|l| w.others(l));
        return make(label, !other, if other { "다른 사람이 쓰는 칸일 수 있음" } else { "이름표가 있는 빈 칸" });
    }
    // One box per letter in a table of its own: the cell around it, or its neighbour, names them.
    if let Some((outer, around)) = w.cell_of(t.para)
        && t.cells.len() <= 60
        && c.width < 3000
    {
        let n = names(w, outer, around);
        if let Some(name) = n.beside.or(n.row).or(n.column) {
            let nth = (0..cell).filter(|&i| f.boxed[i] && f.blank[i] && t.cells[i].width < 3000).count() + 1;
            let sure = !w.others(&name);
            return make(format!("{name} {nth}번째 칸"), sure, "한 글자씩 쓰는 칸");
        }
    }
    make(String::new(), false, "이름표가 없는 빈 칸")
}

/// Is the heading above in the table's first row, with a corner over the row names? Then row and
/// column names belong together: `상류 | 수온`.
fn first_row(t: &Table, cell: usize, n: &Names, f: &Facts) -> bool {
    let c = &t.cells[cell];
    let (Some(h), Some(_)) = (t.covering(0, c.col), &n.column) else { return false };
    let Some(name) = t.covering(c.row, 0) else { return false };
    // The name cell is the first column, and every other row starts with a name as well.
    let first_column = t.cells[name].col + t.cells[name].col_span <= c.col && f.label[name] == n.beside.clone();
    first_column && f.label[h].is_some() && t.cells[h].row_span < t.rows && t.cells[h].row + t.cells[h].row_span <= c.row
}

// ---------------------------------------------------------------- inside a line

struct Line<'w, 'd> {
    w: &'w Whole<'d>,
    para: ParaId,
    /// One entry per item; objects and marks are `\0`.
    ch: Vec<char>,
    used: Vec<bool>,
    found: Vec<(usize, Blank)>,
    above: OnceCell<String>,
    name: OnceCell<Option<String>>,
    others_part: OnceCell<bool>,
    /// Every place, whether the form seems to mean it or not.
    all: bool,
}

/// Longest look back for the words before a gap.
const LOOK: usize = 200;

impl<'w, 'd> Line<'w, 'd> {
    fn new(w: &'w Whole<'d>, para: ParaId, all: bool) -> Self {
        let ch: Vec<char> = w.doc.paras[para].items.iter().map(|i| i.ch().unwrap_or('\0')).collect();
        Line { w, para, used: vec![false; ch.len()], ch, found: vec![], above: OnceCell::new(), name: OnceCell::new(), others_part: OnceCell::new(), all }
    }

    fn scan(mut self, out: &mut Vec<Blank>) {
        self.fields();
        if self.all {
            self.replaceable();
        }
        self.dates();
        self.dotted_dates();
        self.boxes();
        self.signs();
        self.name_beside_sign();
        self.brackets();
        self.underlines();
        self.colons();
        self.units();
        if self.all { self.every_gap() } else { self.wide_gaps() }
        self.found.sort_by_key(|f| f.0);
        out.extend(self.found.into_iter().map(|f| f.1));
    }

    fn at(&self, i: usize) -> char {
        self.ch.get(i).copied().unwrap_or('\n')
    }
    fn space(&self, i: usize) -> bool {
        self.ch.get(i).is_some_and(|&c| is_space(c))
    }
    fn text(&self, r: Range<usize>) -> String {
        self.ch[r].iter().filter(|c| **c != '\0').collect()
    }
    fn starts(&self, at: usize, what: &str) -> bool {
        what.chars().enumerate().all(|(k, c)| self.ch.get(at + k) == Some(&c))
    }
    /// End of the run of spaces from `i`.
    fn spaces_from(&self, i: usize) -> usize {
        (i..self.ch.len()).find(|&k| !self.space(k)).unwrap_or(self.ch.len())
    }
    /// Start of the run of spaces that ends before `i`.
    fn spaces_to(&self, i: usize) -> usize {
        (0..i).rev().find(|&k| !self.space(k)).map_or(0, |k| k + 1)
    }
    fn line_start(&self, i: usize) -> usize {
        let low = i.saturating_sub(LOOK);
        (low..i).rev().find(|&k| self.ch[k] == '\n').map_or(low, |k| k + 1)
    }
    fn line_above(&self) -> String {
        self.above.get_or_init(|| self.w.line_above(self.para)).clone()
    }

    /// Words before `end`, back to a line break, a wide gap or something already taken.
    fn words_before(&self, end: usize) -> String {
        let mut stop = self.spaces_to(end);
        if stop > 0 && matches!(self.ch[stop - 1], ':' | '：') && !self.used[stop - 1] {
            stop = self.spaces_to(stop - 1); // `제출일: 20  년`
        }
        let mut start = stop;
        while start > stop.saturating_sub(LOOK) {
            let k = start - 1;
            if matches!(self.ch[k], '\n' | '\t' | '\0' | ':' | '：') || self.used[k] && !self.space(k) {
                break;
            }
            // A wide gap ends the words, unless it only spreads one word: `대      표`
            if self.space(k) && start - self.spaces_to(start) >= 4 {
                let g = self.spaces_to(start);
                let one = |a: usize, b: usize| b == a + 1 && self.ch[a].is_alphabetic();
                let left_alone = g > 0 && one(g - 1, g) && (g == 1 || !self.ch[g - 2].is_alphanumeric());
                if !(one(start, stop.min(start + 1)) && (start + 1 == stop || self.space(start + 1)) && left_alone) {
                    break;
                }
            }
            start = k;
        }
        tail(&self.text(start..stop))
    }

    /// The words before a place, else the neighbouring cell's, else the line above.
    fn label_around(&self, i: usize) -> String {
        let here = self.words_before(i);
        if has_words(&here) { here } else { self.cell_name().unwrap_or_else(|| self.line_above()) }
    }

    fn cell_name(&self) -> Option<String> {
        let find = || {
            let (table, cell) = self.w.cell_of(self.para)?;
            let n = names(self.w, table, cell);
            n.beside.or(n.row).or(n.column)
        };
        self.name.get_or_init(find).clone()
    }

    fn sure(&self, label: &str) -> bool {
        has_words(label) && !self.w.others(label) && !self.others_part()
    }

    fn add(&mut self, at: Range<usize>, kind: BlankKind, label: String, sure: bool, why: &str, target: Target) -> Option<&mut Blank> {
        if self.used[at.clone()].iter().any(|u| *u) || self.found.len() >= MAX_BLANKS {
            return None;
        }
        self.used[at.clone()].fill(true);
        let low = at.start.saturating_sub(40);
        let from = (low..at.start).rev().find(|&k| self.ch[k] == '\n').map_or(low, |k| k + 1);
        let high = self.ch.len().min(at.end + 25);
        let to = (at.end..high).find(|&k| self.ch[k] == '\n').unwrap_or(high);
        let mut b = new_blank(kind, label, sure, why, target, (self.para, at.clone()));
        b.before = squeeze(&self.text(from..at.start));
        b.after = squeeze(&self.text(at.end..to));
        if b.target == Target::Sign {
            b.refused = Some("서명이나 도장 자리는 사람이 직접 합니다".into());
        }
        self.found.push((at.start, b));
        self.found.last_mut().map(|f| &mut f.1)
    }

    fn gap(&mut self, range: Range<usize>, style: Style, label: String, why: &str) {
        let sure = self.sure(&label);
        let why = if sure || !has_words(&label) { why } else { "다른 사람이 쓰는 자리일 수 있음" };
        let target = Target::Gap { para: self.para, range: range.clone(), style };
        self.add(range, BlankKind::Inline, label, sure, why, target);
    }

    fn fields(&mut self) {
        let doc = self.w.doc;
        let items = &doc.paras[self.para].items;
        for (i, item) in items.iter().enumerate() {
            let Kind::FieldStart(f) = item.kind else { continue };
            let field = &doc.fields[f];
            let same_para = field.end.filter(|e| e.0 == self.para && e.1 > i);
            let end = same_para.map_or(i + 1, |e| e.1);
            let inside = squeeze(&self.text(i + 1..end));
            if !inside.is_empty() && (field.touched || inside != squeeze(&field.guide)) {
                continue;
            }
            let stock = field.guide.trim().is_empty() || field.guide.contains("마우스로 누르고");
            let label = match field.name.trim() {
                "" if stock => self.label_around(i),
                "" => head(&field.guide),
                name => name.to_string(),
            };
            let refused = if same_para.is_none() {
                Some("여러 문단에 걸친 누름틀은 채우지 않습니다")
            } else {
                items[i + 1..end].iter().any(|x| x.ch().is_none()).then_some("누름틀 안에 다른 것이 있어 채우지 않습니다")
            };
            let (sure, guide) = (self.sure(&label), squeeze(&field.guide));
            if let Some(b) = self.add(i..end, BlankKind::Field, label, sure, "누름틀", Target::Field(f)) {
                b.refused = refused.map(String::from);
                b.before = guide;
            }
        }
    }

    // ------------------------------------------------ dates

    /// Behind a unit: skip a note such as `(year)`.
    fn after_note(&self, unit: usize) -> usize {
        let k = unit + 1;
        if self.at(k) == '('
            && let Some(e) = (k..self.ch.len().min(k + 12)).find(|&q| self.ch[q] == ')')
        {
            return e + 1;
        }
        k
    }

    /// Digits that end at `end`: (start, number), up to four of them.
    fn number_before(&self, end: usize) -> Option<(usize, u32)> {
        let n = (0..end).rev().take(5).take_while(|&k| self.ch[k].is_ascii_digit()).count();
        (1..=4).contains(&n).then(|| (end - n, self.text(end - n..end).parse().unwrap_or(0)))
    }

    /// What stands before a unit or dot at `end`, not before `low`: a gap, a number, or both.
    fn part_before(&self, part: Part, low: usize, end: usize) -> Option<(usize, DatePart)> {
        let gap = self.spaces_to(end).max(low);
        let number = self.number_before(gap).filter(|n| n.0 >= low);
        let digits = number.map_or(0, |n| gap - n.0);
        Some(match number {
            // `20  년`, also `20년`: a century that waits for two digits
            Some((start, c @ (19 | 20))) if part == Part::Year && digits == 2 => {
                (start, DatePart { part, gap: Some(gap..end), printed: Some(c) })
            }
            Some((start, v)) if digits != 3 && (part == Part::Year || digits <= 2) => (start, DatePart { part, gap: None, printed: Some(v) }),
            Some(_) => return None,
            None if gap < end => (gap, DatePart { part, gap: Some(gap..end), printed: None }),
            None => return None,
        })
    }

    /// `‘20년 1월 17일` is a year in short; only with all else open does `20년` wait for two digits.
    fn settle_century(&self, start: usize, parts: &mut [DatePart]) {
        let open = parts[1..].iter().all(|p| p.gap.is_some());
        let quoted = start > 0 && matches!(self.ch[start - 1], '‘' | '’' | '\'' | '`' | '′');
        let year = &mut parts[0];
        if year.printed.is_some() && year.gap.as_ref().is_some_and(|g| g.is_empty()) && (!open || quoted) {
            year.gap = None;
        }
    }

    /// `  년  월  일`, and lines that ask only for 년 월 or 월 일.
    fn dates(&mut self) {
        let unit = |c: char| match c {
            '년' => Some(Part::Year),
            '월' => Some(Part::Month),
            '일' => Some(Part::Day),
            _ => None,
        };
        let mut i = 0;
        while i < self.ch.len() {
            let first = i;
            i += 1;
            let Some(part) = unit(self.ch[first]) else { continue };
            let from = first.saturating_sub(40);
            let (start, p) = match self.part_before(part, from, first) {
                Some(x) => x,
                // `월    일` with nothing in front: only a reader can say that it waits for a month
                None if part == Part::Year || self.all && part == Part::Month => (first, DatePart { part, gap: Some(first..first), printed: None }),
                None => continue,
            };
            let (mut parts, mut end, mut last) = (vec![p], self.after_note(first), part as u8);
            let mut k = end;
            while k < self.ch.len() && k < end + 40 {
                match unit(self.ch[k]) {
                    Some(q) if q as u8 > last => {
                        let Some((s, p)) = self.part_before(q, end, k) else { break };
                        if self.spaces_from(end) < s {
                            break; // other words in between
                        }
                        parts.push(p);
                        last = q as u8;
                        end = self.after_note(k);
                        k = end;
                    }
                    Some(_) => break,
                    None if self.space(k) || self.ch[k].is_ascii_digit() => k += 1,
                    None => break,
                }
            }
            self.settle_century(start, &mut parts);
            let wide: usize = parts.iter().filter_map(|p| p.gap.as_ref()).map(|g| g.len()).sum();
            let gaps = parts.iter().filter(|p| p.gap.is_some()).count();
            let before = start.checked_sub(1).map(|k| self.ch[k]);
            let behind = self.at(self.spaces_from(end));
            let glued = before.is_some_and(char::is_alphabetic) && parts[0].gap.as_ref().is_none_or(|g| g.len() < 2)
                || behind.is_alphabetic() && !matches!(behind, '부' | '까' | '에' | '～') && self.spaces_from(end) == end;
            // `생 년 월 일:` and a heading `년 월 일` name a date, they do not wait for one
            let name = matches!(behind, ':' | '：') || !self.all && wide <= gaps && self.w.cell_of(self.para).is_some() && !has_words(&self.text(0..start));
            if parts.len() < 2 || gaps == 0 || glued || name {
                continue;
            }
            self.add_date(start, end, parts, None);
            i = end;
        }
    }

    /// `20  .   .   .` and `  /  /  `
    fn dotted_dates(&mut self) {
        let mut i = 0;
        while i < self.ch.len() {
            let dot = i;
            i += 1;
            let c = self.ch[dot];
            if !matches!(c, '.' | '/') || self.used[dot] {
                continue;
            }
            let Some((start, year)) = self.part_before(Part::Year, dot.saturating_sub(30), dot) else { continue };
            // the second dot, over spaces and digits only
            let next = |from: usize| (from..self.ch.len().min(from + 20)).find(|&k| !self.space(k) && !self.ch[k].is_ascii_digit());
            let Some(second) = next(dot + 1).filter(|&k| self.ch[k] == c && k > dot + 1) else { continue };
            let Some((s, month)) = self.part_before(Part::Month, dot + 1, second) else { continue };
            if self.spaces_from(dot + 1) < s {
                continue;
            }
            let third = next(second + 1).filter(|&k| self.ch[k] == c && k > second + 1);
            let (day, end) = match third {
                Some(k) => (self.part_before(Part::Day, second + 1, k).map(|x| x.1), k + 1),
                None => {
                    let e = self.spaces_from(second + 1);
                    let gap = second + 1..e.min(second + 4);
                    (Some(DatePart { part: Part::Day, gap: Some(gap.clone()), printed: None }).filter(|_| e >= second + 3), gap.end)
                }
            };
            let Some(day) = day else { continue };
            let mut parts = vec![year, month, day];
            self.settle_century(start, &mut parts);
            let wide: usize = parts.iter().filter_map(|p| p.gap.as_ref()).map(|g| g.len()).sum();
            let gaps = parts.iter().filter(|p| p.gap.is_some()).count();
            if gaps < 2 || wide < 3 {
                continue;
            }
            self.add_date(start, end, parts, Some(c));
            i = end;
        }
    }

    /// A number the reader sees beside the date but this tool did not take for a part of it:
    /// `２０２５년`, `(2025)  년`, `2025.  년`, digits cut off by a mark. An item number is none:
    /// `1.    년`, `①   년`.
    fn number_beside(&self, start: usize, end: usize, parts: &[DatePart], dotted: Option<char>) -> bool {
        touching_number(&self.ch, start, parts[0].printed.is_some(), dotted) || parts.last().is_some_and(|p| p.part != Part::Day) && self.goes_on(end)
    }

    /// Behind `  년  월`: a number, or a 일 behind something unread.
    fn goes_on(&self, end: usize) -> bool {
        let next = self.ch[end..].iter().take(20).find(|&&c| c == '\n' || c.is_alphanumeric());
        next.is_some_and(|c| c.is_numeric() || matches!(c, '월' | '일'))
    }

    fn add_date(&mut self, start: usize, end: usize, parts: Vec<DatePart>, dotted: Option<char>) {
        let words = self.words_before(start);
        let label = if has_words(&words) && words.chars().count() <= 20 {
            words
        } else {
            self.cell_name().filter(|n| n.chars().count() <= 20).unwrap_or("날짜".into())
        };
        let mine = !self.w.others(&label) && !self.receipt() && !self.others_part();
        let why = if mine { "날짜" } else { "다른 사람이 쓰는 날짜일 수 있음" };
        let unread = self.number_beside(start, end, &parts, dotted);
        let target = Target::Date { para: self.para, parts };
        if let Some(b) = self.add(start..end, BlankKind::Date, label, mine && !unread, why, target)
            && unread
        {
            b.refused = Some("이미 적힌 숫자를 확실히 읽지 못해 채우지 않습니다".into());
        }
        // `…일 ~        `: the open end of a period
        let tilde = self.spaces_from(end);
        if matches!(self.at(tilde), '~' | '∼' | '～') {
            let e = self.spaces_from(tilde + 1);
            if self.at(e) == '\n' || e - tilde > 3 && matches!(self.at(e), ')' | '(') {
                let target = Target::Gap { para: self.para, range: tilde + 1..e, style: Style::After };
                self.add(tilde..e, BlankKind::Inline, "끝 날짜".into(), mine, "기간의 끝 빈자리", target);
            }
        }
    }

    /// The lines around say that an office has received or allowed something: its part, not ours.
    fn receipt(&self) -> bool {
        let near = self.w.siblings(self.para, true).into_iter().map(|p| self.w.start_of(p)).filter(|t| !t.is_empty());
        near.take(2).any(|t| self.grants(&t))
    }

    fn grants(&self, text: &str) -> bool {
        ["접수함", "접수합니다", "received", "처리함", "인정합니다", "승인합니다", "허가합니다", "증명합니다", "확인합니다", "수리합니다"]
            .iter()
            .any(|w| text.contains(w) && !self.w.own.iter().any(|o| w.contains(o)))
    }

    /// `󰏿 처 리 유 무`: the nearest heading above names another person's part.
    fn others_part(&self) -> bool {
        *self.others_part.get_or_init(|| self.under_others_heading())
    }

    fn under_others_heading(&self) -> bool {
        let sign = |t: &str| t.chars().next().is_some_and(|c| !c.is_alphanumeric() && !matches!(c, '-' | '·' | '◦' | '(' | '※' | '*' | '∙' | 'ㆍ' | '○'));
        self.w
            .siblings(self.para, true)
            .into_iter()
            .map(|p| self.w.start_of(p).replace(' ', ""))
            .find(|t| sign(t) && has_words(t) && t.chars().count() <= 16 && !t.starts_with(BOXES))
            .is_some_and(|t| self.w.others(&t))
    }

    // ------------------------------------------------ boxes

    fn boxes(&mut self) {
        self.digit_boxes();
        let mut marks: Vec<(Range<usize>, Tick)> = Vec::new();
        for i in 0..self.ch.len() {
            let c = self.ch[i];
            if BOXES.contains(&c) && !self.used[i] {
                marks.push((i..i + 1, Tick::Square));
            } else if matches!(c, '[' | '［') {
                let e = self.spaces_from(i + 1);
                if e > i + 1 && matches!(self.at(e), ']' | '］') && !matches!(self.at(e + 1), ':' | '：') {
                    marks.push((i + 1..e, Tick::Bracket));
                }
            }
        }
        marks.extend(self.tick_brackets());
        marks.sort_by_key(|m| m.0.start);
        let front = |m: &Range<usize>| self.ch[..m.start].iter().all(|&c| is_space(c) || c == '\0');
        let alone = marks.len() == 1 && marks[0].1 == Tick::Square && front(&marks[0].0);
        // `□ 신청 내용`: a bullet, not a choice; `□ 부록 ……… 13`: a table of contents
        let (near, asked) = if alone { self.choices_around() } else { (true, true) };
        if !near && !self.all {
            return;
        }
        for n in 0..marks.len() {
            let (r, tick) = marks[n].clone();
            let closing = (tick != Tick::Square) as usize;
            // `2024년 □월`: something blacked out
            let hidden = tick == Tick::Square && self.at(r.end).is_alphabetic() && !self.at(r.end + 1).is_alphanumeric();
            if hidden && !self.all {
                continue;
            }
            let from = r.end + closing;
            let next = marks.get(n + 1).map_or(self.ch.len(), |m| m.0.start - (m.1 != Tick::Square) as usize);
            let mut to = from;
            while to < next && to < from + LOOK && !matches!(self.ch[to], '\n' | '\t' | '\0') {
                if self.space(to) && to > from && self.spaces_from(to) - to >= 2 {
                    break;
                }
                to = if self.space(to) { self.spaces_from(to).min(next) } else { to + 1 };
            }
            let after = head(&self.text(from..to));
            // `부[ ] 모[ ]`: the name stands before the bracket
            let before = if closing == 1 { self.name_touching(r.start - 1) } else { String::new() };
            let label = if has_words(&before) {
                before
            } else if has_words(&after) {
                after
            } else {
                let name = self.cell_name().unwrap_or_default();
                if marks.len() > 1 && has_words(&name) { format!("{name} {}번째", n + 1) } else { self.label_around(r.start - closing) }
            };
            // 확인서 or 접수 here names what is chosen, not who writes
            let sure = has_words(&label) && asked && !self.grants(&self.text(from..next)) && !self.others_part();
            let target = Target::Box { para: self.para, range: r.clone(), tick };
            self.add(r, BlankKind::Box, label, sure, "고르는 자리", target);
        }
    }

    /// `(  )  (  )  (  )` or `있다(  ) 없다(  )`: brackets to tick, not to write words in.
    fn tick_brackets(&self) -> Vec<(Range<usize>, Tick)> {
        let mut all = Vec::new();
        let mut i = 0;
        while i < self.ch.len() {
            if self.ch[i] == '(' {
                let e = self.spaces_from(i + 1);
                if e > i + 1 && e - i <= 6 && self.at(e) == ')' {
                    all.push(i + 1..e);
                    i = e;
                }
            }
            i += 1;
        }
        // Between two of them only spaces or a short word glued to the next bracket, and no unit.
        let tick = |a: &Range<usize>, b: &Range<usize>| {
            let between = squeeze(&self.text(a.end + 1..b.start - 1));
            let unit = UNITS.iter().any(|u| self.starts(a.end + 1, u) || self.starts(b.end + 1, u));
            // `신규( )계속( )종료( )`: every one behind its own word
            let named = self.all && a.start >= 2 && self.ch[a.start - 2].is_alphanumeric() && self.ch[b.start - 2].is_alphanumeric();
            let glued = named || !self.at(a.end + 1).is_alphanumeric();
            !unit && glued && between.chars().count() <= 8 && (named || !between.contains(['.', ',', '다']))
        };
        let good: Vec<bool> = (0..all.len())
            .map(|k| k > 0 && tick(&all[k - 1], &all[k]) || k + 1 < all.len() && tick(&all[k], &all[k + 1]))
            .collect();
        all.into_iter().zip(good).filter(|x| x.1).map(|x| (x.0, Tick::Paren)).collect()
    }

    /// `□□□-□□`: one box per letter.
    fn digit_boxes(&mut self) {
        let mut i = 0;
        while i < self.ch.len() {
            if !BOXES.contains(&self.ch[i]) {
                i += 1;
                continue;
            }
            let mut boxes = vec![i];
            let mut k = i + 1;
            while k < self.ch.len() {
                if BOXES.contains(&self.ch[k]) {
                    boxes.push(k);
                } else if !(matches!(self.ch[k], '-' | '–') && BOXES.contains(&self.at(k + 1))) {
                    break;
                }
                k += 1;
            }
            if boxes.len() >= 3 {
                let label = self.label_around(i);
                let label = if has_words(&label) { label } else { self.cell_name().unwrap_or(label) };
                let sure = self.sure(&label);
                self.add(i..k, BlankKind::Inline, label, sure, "한 글자씩 쓰는 네모", Target::Digits { para: self.para, boxes });
            }
            i = k;
        }
    }

    /// Words glued to position `end` from the left, over single spaces only.
    fn name_touching(&self, end: usize) -> String {
        let mut start = end;
        while start > end.saturating_sub(LONGEST) && !self.used[start - 1] {
            let c = self.ch[start - 1];
            let wide = is_space(c) && (start == end || start >= 2 && self.space(start - 2));
            if matches!(c, '\n' | '\t' | '\0' | ']' | '］' | ')' | ':' | '：') || wide {
                break;
            }
            start -= 1;
        }
        tail(&self.text(start..end))
    }

    /// For a line with one box in front: do other boxes stand with it, and is it sure that the
    /// reader is to choose?
    fn choices_around(&self) -> (bool, bool) {
        let doc = self.w.doc;
        let boxed = |t: &str| t.contains(BOXES);
        let text = |p: &ParaId| self.w.start_of(*p);
        let front = |p: &ParaId| text(p).starts_with(BOXES);
        let (up, down) = (self.w.siblings(self.para, true), self.w.siblings(self.para, false));
        if let Some((table, cell)) = self.w.cell_of(self.para) {
            let t = &doc.tables[table];
            let c = &t.cells[cell];
            let has = |row: u32, col: u32| t.covering(row, col).is_some_and(|i| i != cell && self.w.facts[table].boxes[i]);
            let beside = c.col > 0 && has(c.row, c.col - 1)
                || has(c.row, c.col.saturating_add(c.col_span))
                || c.row > 0 && has(c.row - 1, c.col)
                || has(c.row.saturating_add(c.row_span), c.col);
            let same_cell = up.iter().chain(&down).any(front);
            return (beside || same_cell, true);
        }
        let last = self.ch.iter().rev().find(|c| !is_space(**c));
        let contents = self.ch.contains(&'\t') || last.is_some_and(char::is_ascii_digit);
        let lines = up.first().is_some_and(front) || down.first().is_some_and(front);
        // In the body, headings start with □ too: only a question makes it sure.
        let question = up.iter().map(text).find(|t| !t.is_empty() && !boxed(t)).unwrap_or_default();
        (lines && !contents, CHOOSE.iter().any(|w| question.contains(w)))
    }

    // ------------------------------------------------ signatures

    fn signs(&mut self) {
        let mut i = 0;
        let mut last_end = None;
        while i < self.ch.len() {
            let known = SIGN.iter().find(|s| self.starts(i, s)).map(|s| i + s.chars().count());
            let Some(end) = known.or_else(|| self.all.then(|| self.stamp_words(i)).flatten()) else {
                i += 1;
                continue;
            };
            let gap = self.spaces_to(i);
            if last_end == Some(gap) {
                last_end = Some(end);
                i = end; // `㊞ (Signature)`: one place
                continue;
            }
            if i - gap >= 3 {
                let colon = gap > 0 && matches!(self.ch[gap - 1], ':' | '：');
                let label = self.words_before(gap - colon as usize);
                // `본 인` in the cell to the left, the gap and the seal in this one
                let label = if gap == 0 { self.cell_name().unwrap_or(label) } else { label };
                if has_words(&label) {
                    self.gap(gap..i, Style::Middle, label, "서명 앞에 이름을 쓰는 자리");
                }
            }
            self.add(i..end, BlankKind::Inline, "서명이나 도장".into(), false, "서명이나 도장 자리", Target::Sign);
            last_end = Some(end);
            i = end;
        }
    }

    /// `(인 또는 서명)`, `(사업자 직인)`: brackets that end in a word for a stamp.
    fn stamp_words(&self, i: usize) -> Option<usize> {
        if self.ch[i] != '(' {
            return None;
        }
        let end = (i + 1..self.ch.len().min(i + 16)).find(|&k| self.ch[k] == ')')?;
        let words = squeeze(&self.text(i + 1..end));
        // `(수행 주관부서명)` is no signature
        let last = words.rsplit([' ', '·', '/']).next().unwrap_or_default();
        let stamp = matches!(last, "서명" | "날인" | "도장" | "인감") || last.ends_with("직인") || last == "인" && words.contains("서명");
        (stamp && !words.contains(['(', ','])).then_some(end + 1)
    }

    /// `신청인` in one cell and `(서명 또는 인)` in the next: the name goes behind the word.
    fn name_beside_sign(&mut self) {
        let Some((table, cell)) = self.w.cell_of(self.para) else { return };
        let t = &self.w.doc.tables[table];
        let c = &t.cells[cell];
        if c.paras.len() != 1 {
            return;
        }
        let Some(next) = t.covering(c.row, c.col.saturating_add(c.col_span)) else { return };
        let words = squeeze(&self.w.doc.cell_text(table, next));
        let text = squeeze(&self.text(0..self.ch.len().min(LOOK)));
        let last = (0..self.ch.len()).rev().find(|&k| !self.space(k) && self.ch[k] != '\0');
        if SIGN.iter().any(|s| words.starts_with(s))
            && has_words(&text)
            && text.chars().count() <= 15
            && !text.ends_with([':', '：'])
            && let Some(k) = last
        {
            let label = tail(&text);
            let sure = self.sure(&label);
            let target = Target::Gap { para: self.para, range: k + 1..self.ch.len(), style: Style::After };
            if let Some(b) = self.add(k..self.ch.len(), BlankKind::Inline, label, sure, "서명 칸 앞에 이름을 쓰는 자리", target) {
                b.before = text;
            }
        }
    }

    // ------------------------------------------------ gaps

    fn brackets(&mut self) {
        // A sentence that explains how to fill in, and a table drawn with letters, ask for nothing.
        let first = self.ch.iter().find(|c| !is_space(**c) && **c != '\0');
        let note = matches!(first, Some('※' | '*')) && !self.all;
        let drawn = !self.all && self.ch.iter().filter(|c| **c == '|').count() >= 2;
        for i in 0..self.ch.len() {
            if self.ch[i] == '(' && !note && !drawn {
                self.phone(i);
            }
            let close = match self.ch[i] {
                '(' => ')',
                '（' => '）',
                '〔' => '〕',
                '〈' => '〉',
                '{' => '}',
                _ => continue,
            };
            let e = self.spaces_from(i + 1);
            if e == i + 1 {
                continue;
            }
            // `(    )` or `(    원)`
            let Some(end) = (e..self.ch.len().min(e + 4)).find(|&k| self.ch[k] == close) else { continue };
            let unit = self.text(e..end);
            if !unit.is_empty() && !(e - i > 2 && UNITS.contains(&unit.as_str())) {
                continue;
            }
            let after = end + 1;
            let told = !self.all && (self.starts(self.spaces_from(after), "안에") || self.starts(self.spaces_from(after), "안의") || self.starts(self.spaces_from(after), "속에"));
            if note || drawn || told || matches!(self.at(after), ':' | '：') {
                continue;
            }
            let label = match UNITS.iter().find(|c| self.starts(after, c)) {
                Some(c) if has_words(c) && !c.is_ascii() => c.to_string(),
                _ => self.label_around(i),
            };
            self.gap(i + 1..e, Style::Middle, label, "괄호 안 빈자리");
        }
    }

    /// `                 (☏            )`: the usual cell for an address and a telephone number.
    fn phone(&mut self, open: usize) {
        let Some(close) = (open..self.ch.len().min(open + 60)).find(|&k| self.ch[k] == ')') else { return };
        let gap = self.spaces_to(close);
        let inside = squeeze(&self.text(open + 1..gap.max(open + 1)));
        if close - gap < 4 || inside.is_empty() || inside.chars().count() > 8 || inside.ends_with([':', '：']) || self.used[gap] {
            return;
        }
        let label = if inside.contains(['☏', '☎', '℡']) { "전화".into() } else { tidy(&inside) };
        if has_words(&label) {
            self.gap(gap..close, Style::Middle, label, "괄호 안 빈자리");
            let start = self.spaces_to(open);
            if start == 0
                && open >= 10
                && !self.used[0]
                && let Some(name) = self.cell_name()
            {
                self.gap(0..open, Style::Middle, name, "이름표가 있는 칸의 빈자리");
            }
        }
    }

    fn underlines(&mut self) {
        let doc = self.w.doc;
        let items = &doc.paras[self.para].items;
        let lined = |i: usize| doc.shapes.get(items[i].shape as usize).is_some_and(|s| s.underline);
        let mut i = 0;
        let mut found = Vec::new();
        while i < self.ch.len() {
            let c = self.ch[i];
            if matches!(c, '_' | '＿') {
                let e = (i..self.ch.len()).find(|&k| self.ch[k] != c).unwrap_or(self.ch.len());
                if e - i >= 2 {
                    found.push((i..e, Style::Underscore));
                }
                i = e;
            } else if is_space(c) && lined(i) {
                let e = (i..self.ch.len()).find(|&k| !self.space(k) || !lined(k)).unwrap_or(self.ch.len());
                // Underlined words often drag a few spaces along: that is emphasis, not a gap.
                let worded = |k: usize| self.ch.get(k).is_some_and(|c| c.is_alphanumeric()) && lined(k);
                let emphasis = i > 0 && worded(i - 1) || worded(e);
                if e - i >= if emphasis { 10 } else { 3 } {
                    found.push((i..e, Style::Middle));
                }
                i = e;
            } else {
                i += 1;
            }
        }
        // A line of nothing but underlined spaces may be a drawn rule.
        let worded = self.ch.iter().any(|c| c.is_alphanumeric());
        for (r, style) in found {
            if self.used[r.clone()].iter().any(|u| *u) {
                continue;
            }
            let label = self.words_before(r.start);
            let label = if has_words(&label) { label } else { tail(&self.text(self.line_start(r.start)..r.start)) };
            let label = if has_words(&label) { label } else { self.line_above() };
            let sure = self.sure(&label) && (worded || style == Style::Underscore);
            let target = Target::Gap { para: self.para, range: r.clone(), style };
            self.add(r, BlankKind::Inline, label, sure, "밑줄 빈자리", target);
        }
    }

    /// `이름:` with nothing (or a wide gap) behind it.
    fn colons(&mut self) {
        for i in 0..self.ch.len() {
            if !matches!(self.ch[i], ':' | '：') {
                continue;
            }
            let e = self.spaces_from(i + 1);
            let at_end = matches!(self.at(e), '\n' | '\t');
            let closed = matches!(self.at(e), ')' | ']' | '）') && e - i > 1;
            // `Swap:      32452`: the wide gap only lines up a value that is there
            let wide = e - i > 3 && self.another_label_follows(e) || e - i > 5 && self.short_word_at(e);
            if !(at_end || closed || wide) || self.at(e) == '\0' {
                continue;
            }
            let label = self.words_before(i);
            let long = label.split('(').next().unwrap_or("").chars().count() > 20;
            if !has_words(&label) || long || label.ends_with(['다', '오', '음']) && label.contains(' ') {
                continue;
            }
            // `사업명 : |      `: the cell to the right is the place
            if at_end && self.blank_to_the_right() {
                continue;
            }
            // The answer may already stand in the lines below: `준비물:` followed by a list.
            let last = at_end && e == self.ch.len() && self.w.doc.paras[self.para].home == Home::Body;
            if last && self.next_line_is_a_list() {
                continue;
            }
            let prose = last && self.next_line_is_prose();
            let sure = self.sure(&label) && !prose;
            let why = match (sure, prose) {
                (true, _) => "이름표 뒤 빈자리",
                (_, true) => "아래 줄이 그 내용일 수 있음",
                _ => "다른 사람이 쓰는 자리일 수 있음",
            };
            let style = if at_end { Style::After } else { Style::Middle };
            if e == i + 1 {
                // no gap at all: the value goes right behind the colon
                let (target, colon) = (Target::Gap { para: self.para, range: e..e, style }, self.ch[i]);
                if let Some(b) = self.add(i..i + 1, BlankKind::Inline, label, sure, why, target) {
                    b.before.push(colon);
                }
            } else {
                let target = Target::Gap { para: self.para, range: i + 1..e, style };
                self.add(i + 1..e, BlankKind::Inline, label, sure, why, target);
            }
        }
    }

    /// `농도 :          M`: a unit, not a value that was only pushed to the right.
    fn short_word_at(&self, at: usize) -> bool {
        let n = (at..self.ch.len()).take(4).take_while(|&k| self.ch[k].is_alphabetic() || self.ch[k] == '%').count();
        (1..=2).contains(&n)
    }

    /// From `at` on: a new `이름:`, before any wide gap.
    fn another_label_follows(&self, at: usize) -> bool {
        let mut k = at;
        while k < self.ch.len().min(at + LOOK) && !matches!(self.ch[k], '\n' | '\t') {
            match self.ch[k] {
                ':' | '：' => return !self.ch[at].is_ascii_digit(),
                c if is_space(c) && self.spaces_from(k) - k >= 4 => return false,
                _ => k += 1,
            }
        }
        false
    }

    fn blank_to_the_right(&self) -> bool {
        let Some((table, cell)) = self.w.cell_of(self.para) else { return false };
        let (t, c) = (&self.w.doc.tables[table], &self.w.doc.tables[table].cells[cell]);
        c.paras.last() == Some(&self.para)
            && t.covering(c.row, c.col.saturating_add(c.col_span)).is_some_and(|i| self.w.facts[table].blank[i])
    }

    fn next_line_is_prose(&self) -> bool {
        self.w.siblings(self.para, false).first().is_some_and(|&p| {
            let t = self.w.doc.words(p);
            has_words(&t) && !t.contains([':', '：', '_', '□']) && !t.contains("    ") && !SIGN.iter().any(|s| t.contains(s))
        })
    }

    fn next_line_is_a_list(&self) -> bool {
        let own = squeeze(&self.text(0..self.ch.len().min(LOOK))).chars().next();
        self.w.siblings(self.para, false).first().is_some_and(|&p| {
            let t = self.w.start_of(p);
            // the next item of the same list is no answer to this one
            t.chars().next() != own
                && (t.starts_with(['-', '·', '•', '○', '①', '※', '▪', '*']) || t.starts_with(|c: char| c.is_ascii_digit()) && t.contains(". "))
        })
    }

    /// What is left: a wide gap in a line that has other blanks, or beside words that all stand in
    /// brackets in a named cell, `(시작)          (끝)`. Never sure: a person decides.
    fn wide_gaps(&mut self) {
        const WIDE: usize = 5;
        let (mut depth, mut plain) = (0i32, false);
        for &c in &self.ch {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => plain |= depth <= 0 && !is_space(c) && c != '\0',
            }
        }
        let named = !plain && self.ch.contains(&'(') && self.cell_name().is_some();
        if self.found.is_empty() && !named {
            return;
        }
        let mut i = 0;
        while i < self.ch.len() {
            let e = self.spaces_from(i);
            if e == i {
                i += 1;
                continue;
            }
            let last = e == self.ch.len();
            if i > 0 && !matches!(self.ch[i - 1], '\n' | '\0') && e - i >= WIDE && (!last || named) && self.at(e) != '\0' && !self.used[i..(e + 1).min(self.ch.len())].contains(&true) {
                let label = self.words_before(i);
                if has_words(&label) {
                    let target = Target::Gap { para: self.para, range: i..e, style: Style::Middle };
                    self.add(i..e, BlankKind::Inline, label, false, "넓은 빈자리인데 쓰는 곳인지 확실하지 않음", target);
                }
            }
            i = e;
        }
        let end = self.ch.len();
        if named && self.ch.last() == Some(&')') && !self.used[end - 1] {
            let label = self.words_before(end);
            let target = Target::Gap { para: self.para, range: end..end, style: Style::After };
            if let Some(b) = self.add(end - 1..end, BlankKind::Inline, label, false, "괄호 뒤가 쓰는 곳인지 확실하지 않음", target) {
                b.before.push(')');
            }
        }
    }

    /// Every run of spaces that nothing else has claimed, both sides of `~`, and the end of a line.
    fn every_gap(&mut self) {
        let len = self.ch.len();
        let mut found: Vec<Range<usize>> = Vec::new();
        let mut i = 0;
        while i < len {
            let e = self.spaces_from(i);
            if e == i {
                // several prompts in one paragraph: the end of each line
                if self.ch[i] == '\n' {
                    let end = self.spaces_to(i);
                    if end > 0 && !matches!(self.ch[end - 1], '\n' | '\0') {
                        found.push(end..i);
                    }
                }
                // `~     쪽`, `/ 20`: a place even without a space
                let sign = matches!(self.ch[i], '~' | '∼' | '～') || self.ch[i] == '/' && self.ch[..i].iter().all(|c| is_space(*c));
                if sign && (i == 0 || !self.space(i - 1)) {
                    found.push(i..i);
                }
                if sign && !self.space(i + 1) && i + 1 < len {
                    found.push(i + 1..i + 1);
                }
                // `20  .월`: the month has no room of its own
                if self.ch[i] == '.' && matches!(self.at(i + 1), '월' | '일') && !self.at(i + 2).is_alphanumeric() {
                    found.push(i + 1..i + 1);
                }
                i += 1;
                continue;
            }
            let by_sign = i > 0 && matches!(self.ch[i - 1], '~' | '∼' | '～') || matches!(self.at(e), '~' | '∼' | '～' | '/');
            // one space is enough before a unit: `제 호`, `금 원`
            let unit = UNITS.iter().chain(&["년차", "원정", "통", "부", "동", "세대", "층", "매", "장", "대", "인"]).any(|u| {
                self.starts(e, u) && !self.at(e + u.chars().count()).is_alphanumeric()
            });
            // `   지방법원`: a name may belong in front of a short line
            let least = if i == 0 { if len - e <= 40 { 2 } else { 4 } } else if unit || by_sign { 1 } else { 2 };
            if e < len && self.ch[e] != '\n' && e - i >= least {
                found.push(i..e);
            }
            i = e;
        }
        // `(    )` alone in a cell, with something to write in front: `상 (중)`
        let first = self.spaces_from(0);
        if self.w.cell_of(self.para).is_some() && matches!(self.at(first), '(' | '[') && first < 4 {
            found.push(0..first);
        }
        // `%` or `원` alone in a cell
        if UNITS.contains(&squeeze(&self.text(0..len.min(12))).as_str()) && !self.space(0) {
            found.push(0..0);
        }
        let end = self.spaces_to(len);
        let free = |r: &Range<usize>, used: &[bool]| !used[r.clone()].contains(&true);
        let taken = end > 0 && self.used[end - 1] || !free(&(end..len), &self.used);
        if end > 0 && !taken && self.ch[end - 1] != '\0' && !found.contains(&(len..len)) {
            found.push(end..len);
        }
        found.sort_by_key(|r| (r.start, r.end));
        found.dedup();
        let mut last = None;
        let samples = stand_ins(&self.ch);
        for r in found {
            // `내역        000원`: the sample is the place, not the gap in front of it
            if r.end < len && samples.iter().any(|s| s.start == r.end) {
                continue;
            }
            // one mark for one place
            if r.is_empty() && last == Some(r.start) {
                continue;
            }
            last = Some(r.end);
            // never between two marks, or inside something already found
            if !free(&r, &self.used) || r.is_empty() && r.start > 0 && r.start < len && self.used[r.start - 1] && self.used[r.start] {
                continue;
            }
            let label = self.words_before(r.start);
            let label = if has_words(&label) { label } else { self.cell_name().unwrap_or_default() };
            let style = if r.end == len || r.is_empty() || self.ch[r.end] == '\n' { Style::After } else { Style::Middle };
            let target = Target::Gap { para: self.para, range: r.clone(), style };
            self.add(r, BlankKind::Inline, label, true, "빈자리", target);
        }
    }

    /// Printed letters that make room for the value: stand-ins, and `   :   ` for a time.
    fn replaceable(&mut self) {
        let mut found: Vec<(Range<usize>, &str)> = stand_ins(&self.ch).into_iter().map(|r| (r, "견본")).collect();
        for k in 0..self.ch.len() {
            if !matches!(self.ch[k], ':' | '：') {
                continue;
            }
            let (s, e) = (self.spaces_to(k), self.spaces_from(k + 1));
            let open = s == 0 || matches!(self.ch[s - 1], '~' | '∼' | '～' | '(' | '\n');
            let close = matches!(self.at(e), '~' | '∼' | '～' | ')' | '\n');
            if open && close && s < k && (e > k + 1 || e == self.ch.len()) {
                found.push((s..e, "시각"));
            }
        }
        for (r, why) in found {
            let text = self.text(r.clone());
            let date = why == "견본" && (text.starts_with("20") || text.starts_with("19")) && text.contains('.');
            let label = self.words_before(r.start);
            let label = if has_words(&label) { label } else { self.cell_name().unwrap_or_default() };
            let target = Target::Gap { para: self.para, range: r.clone(), style: Style::Replace };
            self.add(r, if date { BlankKind::Date } else { BlankKind::Inline }, label, true, why, target);
        }
    }

    fn unit_ends(&self, end: usize) -> bool {
        matches!(self.at(self.spaces_from(end)), '\n' | ')' | ',' | '.' | '(' | '\t')
    }

    /// `   학년   반   번`, `제    호`
    fn units(&mut self) {
        let sum = self.ch.iter().any(|c| matches!(c, '+' | '＋' | '×' | '÷' | '＝' | '='));
        for i in 0..self.ch.len() {
            let Some(c) = UNITS.iter().filter(|c| self.starts(i, c)).max_by_key(|c| c.len()) else { continue };
            let end = i + c.chars().count();
            if self.at(end).is_alphanumeric() {
                continue;
            }
            let gap = self.spaces_to(i);
            if i - gap < 2 {
                continue;
            }
            let before = &self.ch[self.line_start(gap)..gap];
            let start = before.is_empty();
            // Single letters after a wide gap are more often a spread-out word: `성    명`, `기    일`
            let after_unit = UNITS.iter().any(|k| ends_with(before, k)) && !matches!(*c, "명" | "일" | "월" | "급") && !(*c == "시" && before.last() == Some(&'일'));
            let ok = start || matches!(before.last(), Some(':' | '：' | ',' | '/')) || c == &"호" && before.last() == Some(&'제') || after_unit;
            // `(평점   년 + 특허   년) / 4`: words and units of a sum
            let word = before.last().is_some_and(|c| c.is_alphanumeric());
            let ok = ok || sum && word;
            // `(부가세 포함       원)`: a whole word before the gap, so no spread-out word
            let whole_word = before.len() >= 2 && before[before.len() - 2..].iter().all(|c| c.is_alphanumeric());
            let far = i - gap >= 5 && (whole_word || before.last() == Some(&'총')) && self.unit_ends(end);
            let ok = ok || far;
            // `   년` alone in a cell counts only when the cell has a name.
            let name = if start { self.cell_name() } else { None };
            let lonely = start && self.ch.len() == end && name.is_none();
            if ok && !lonely {
                let label = match name {
                    Some(n) => format!("{n} {c}"),
                    None if sum && word || far => self.words_before(gap),
                    None => c.to_string(),
                };
                self.gap(gap..i, Style::Middle, label, "단위 앞 빈자리");
            }
        }
    }
}
