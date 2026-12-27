//! What was changed, by whom, from what to what — enough to take every change back later and to
//! leave alone what a person has edited since. The format is described in `hwp/tool/docs/기록.md`.
use crate::blank::{empties, squeeze};
use crate::check;
use crate::doc::*;
use crate::edit::{self, Edit};
use crate::error::{Code, Error, Result};
use crate::fill::Plan;
use crate::sha256_hex;
use serde::{Deserialize, Serialize};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};

pub const FORMAT: &str = "geul.record/3";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub format: String,
    /// Oldest first. A copy made from a copy carries the earlier requests along.
    pub requests: Vec<Request>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// One call = one id: everything under it is taken back together.
    pub id: String,
    /// UTC, `2026-12-25T13:50:12Z`.
    pub at: String,
    pub by: By,
    pub feature: String,
    pub from: File,
    pub to: File,
    pub changes: Vec<Change>,
    /// What `doc.edit` and `doc.new` did, step by step. Not taken back one by one: the file it was
    /// made from (`from`) is still there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Did>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Did {
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct By {
    /// cli | mcp | external
    pub kind: String,
    /// What the caller calls itself: a label, not a proof.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub blank: String,
    pub label: String,
    /// For people: `표 0, 1행 2열`.
    pub place: String,
    #[serde(rename = "where")]
    pub at: Where,
    pub from: String,
    pub to: String,
    /// A click-here field that was untouched before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub field: bool,
    /// sha256 of the words of the whole cell (or body paragraph) before and after the request.
    /// If the words are no longer `spot_after`, somebody has edited there since.
    pub spot_before: String,
    pub spot_after: String,
    /// What stands around the spot: how it is known again in a document that has changed.
    pub near: Near,
}

/// The same words elsewhere do not make a place the same place: undo needs all of this to fit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Near {
    Cell {
        /// Lines around the outermost table.
        lines: Lines,
        /// One for each table around the place, as in `where.steps`.
        tables: Vec<Ring>,
        alike: Alike,
    },
    Body {
        lines: Lines,
        alike: Alike,
    },
}

/// Lines of the body around a place. Blank ones do not count; one that holds a table does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lines {
    /// The next line up, and the nearest three with words. Fewer than three: there are no more.
    pub above: Vec<Line>,
    /// The next two down; fewer: the end. Not looked at around a table.
    pub below: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// 0 = the next one.
    pub far: usize,
    /// sha256 of its words, and of `\n<rows>x<cols>` for a table in it.
    pub words: String,
    /// This request filled that line too: only the words up to its colon count, so that a person
    /// may correct it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub label: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ring {
    /// Rows or columns added or removed: nothing in this table is taken back.
    pub rows: u32,
    pub cols: u32,
    pub cells: usize,
    /// The nearest cells with words to the left and above, which this request did not change.
    pub printed: Vec<Printed>,
    /// The column of the name at the left: its number, and sha256 of all words in it. A row that
    /// went and another with the same name that came show here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<(u32, String)>,
    /// sha256 of the whole row's words, when nothing to the left names the row, or another row
    /// has the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
}

/// Forms repeat themselves. All places with these surroundings, whatever they say: if one of
/// them has changed, nobody can tell which is which, and none is taken back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alike {
    /// This place among them (from 0), and how many there are.
    pub nth: usize,
    pub of: usize,
    /// sha256 of the words of all of them, in order.
    pub words: String,
    /// How many cells or lines of the whole document read exactly like this place. More of them
    /// now: a person has written the same words, and nobody can tell whose are whose.
    pub same: usize,
    /// The form has more places like this one: sha256 of all words of the document above it.
    /// Nothing less tells the blocks of a form that repeats itself apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Printed {
    /// Number of the cell in the table.
    pub cell: usize,
    /// sha256 of its words.
    pub words: String,
}

/// Indexes from 0, as the rhwp engine counts them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Where {
    pub section: usize,
    /// From the body inwards, one step per table; empty = in the body itself.
    pub steps: Vec<Step>,
    /// Paragraph in the innermost cell, or in the section's body.
    pub paragraph: usize,
    /// UTF-16 units of the paragraph's text before the change, in the file before and after.
    pub offset: usize,
    pub offset_after: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Step {
    /// Paragraph that holds the table, the table's number among that paragraph's controls, cell.
    pub paragraph: usize,
    pub control: usize,
    pub cell: usize,
}

/// Where a cell or a body paragraph is.
type Spot = (usize, Vec<Step>, Option<usize>);

struct Places<'d> {
    doc: &'d Doc,
    /// Number of each paragraph in its cell or in its section's body.
    index: Vec<usize>,
    /// Body paragraphs with words, in order.
    lines: Vec<ParaId>,
    hashes: RefCell<HashMap<ParaId, String>>,
    /// Lines by the labels of the lines around them.
    slots: OnceCell<HashMap<(usize, String, String), Vec<ParaId>>>,
    /// How many cells and lines say the same.
    counts: OnceCell<HashMap<String, usize>>,
    columns: RefCell<HashMap<(TableId, u32), String>>,
    names: RefCell<HashMap<(TableId, u32), HashMap<String, usize>>>,
    looks: RefCell<HashMap<ParaId, String>>,
    /// sha256 of everything up to each paragraph.
    chain: OnceCell<Vec<String>>,
    /// How many lines begin alike, up to their colon.
    labels: OnceCell<HashMap<String, usize>>,
}

impl<'d> Places<'d> {
    fn new(doc: &'d Doc) -> Self {
        let mut index = vec![0; doc.paras.len()];
        let mut body = vec![0; doc.sections];
        for (p, para) in doc.paras.iter().enumerate() {
            if para.home == Home::Body {
                index[p] = body[para.section];
                body[para.section] += 1;
            }
        }
        for c in doc.tables.iter().flat_map(|t| &t.cells) {
            for (n, &p) in c.paras.iter().enumerate() {
                index[p] = n;
            }
        }
        let written = |p: &ParaId| doc.paras[*p].home == Home::Body && !doc.paras[*p].is_blank();
        let lines = (0..doc.paras.len()).filter(written).collect();
        Places { doc, index, lines, hashes: RefCell::default(), slots: OnceCell::new(), counts: OnceCell::new(), columns: RefCell::default(), names: RefCell::default(), looks: RefCell::default(), chain: OnceCell::new(), labels: OnceCell::new() }
    }

    /// Steps from the body to a paragraph; `None` in text boxes and the like.
    fn steps(&self, para: ParaId) -> Option<Vec<Step>> {
        let mut out = Vec::new();
        let mut p = para;
        loop {
            match self.doc.paras[p].home {
                Home::Body => {
                    out.reverse();
                    return Some(out);
                }
                Home::Other { .. } => return None,
                Home::Cell { table, cell } => {
                    let host = self.doc.tables[table].para;
                    let is_control = |k: &Kind| matches!(k, Kind::Table(_) | Kind::Object(_) | Kind::FieldStart(_) | Kind::OtherField(true));
                    let items = &self.doc.paras[host].items;
                    let at = items.iter().position(|i| i.kind == Kind::Table(table))?;
                    let control = items[..at].iter().filter(|i| is_control(&i.kind)).count();
                    out.push(Step { paragraph: self.index[host], control, cell });
                    p = host;
                }
            }
        }
    }

    /// The words of the whole cell, or of the body paragraph.
    fn words(&self, para: ParaId) -> String {
        match self.doc.paras[para].home {
            Home::Cell { table, cell } => {
                let lines: Vec<String> = self.doc.tables[table].cells[cell].paras.iter().map(|&p| self.doc.paras[p].text()).collect();
                lines.join("\n")
            }
            _ => self.doc.paras[para].text(),
        }
    }

    /// `para` is the first paragraph of a cell, or a body paragraph.
    fn hash(&self, para: ParaId) -> String {
        let key = match self.doc.paras[para].home {
            Home::Cell { table, cell } => self.doc.tables[table].cells[cell].paras[0],
            _ => para,
        };
        self.hashes.borrow_mut().entry(key).or_insert_with(|| sha256_hex(self.words(key).as_bytes())).clone()
    }

    fn same(&self, para: ParaId) -> usize {
        let counts = self.counts.get_or_init(|| {
            let mut all: HashMap<String, usize> = HashMap::new();
            let cells = self.doc.tables.iter().flat_map(|t| &t.cells).filter_map(|c| c.paras.first());
            for &p in self.lines.iter().chain(cells) {
                *all.entry(self.hash(p)).or_default() += 1;
            }
            all
        });
        counts.get(&self.hash(para)).copied().unwrap_or(0)
    }

    /// How a cell or line looks to its neighbours: its words, and the size of every table in it.
    fn look(&self, para: ParaId) -> String {
        let doc = self.doc;
        let paras = match doc.paras[para].home {
            Home::Cell { table, cell } => &doc.tables[table].cells[cell].paras[..],
            _ => std::slice::from_ref(&para),
        };
        if let Some(h) = self.looks.borrow().get(&paras[0]) {
            return h.clone();
        }
        let table = |i: &Item| if let Kind::Table(t) = i.kind { Some(&doc.tables[t]) } else { None };
        let sizes: String = paras.iter().flat_map(|&p| &doc.paras[p].items).filter_map(table).map(|t| format!("\n{}x{}", t.rows, t.cols)).collect();
        let h = if sizes.is_empty() { self.hash(para) } else { sha256_hex((self.words(para) + &sizes).as_bytes()) };
        self.looks.borrow_mut().insert(paras[0], h.clone());
        h
    }

    fn cell_hash(&self, table: TableId, cell: usize) -> Option<String> {
        self.doc.tables[table].cells.get(cell)?.paras.first().map(|&p| self.look(p))
    }

    fn column_hash(&self, table: TableId, col: u32) -> String {
        if let Some(h) = self.columns.borrow().get(&(table, col)) {
            return h.clone();
        }
        let t = &self.doc.tables[table];
        let mut cells: Vec<usize> = (0..t.rows).filter_map(|r| t.covering(r, col)).collect();
        cells.dedup();
        let h = self.all_words(cells.into_iter().map(|c| self.cell_hash(table, c)));
        self.columns.borrow_mut().insert((table, col), h.clone());
        h
    }

    /// Another cell of this column says the same.
    fn repeated(&self, table: TableId, cell: usize) -> bool {
        let t = &self.doc.tables[table];
        let col = t.cells[cell].col;
        let mut names = self.names.borrow_mut();
        let all = names.entry((table, col)).or_insert_with(|| {
            let mut cells: Vec<usize> = (0..t.rows).filter_map(|r| t.covering(r, col)).collect();
            cells.dedup();
            let mut all = HashMap::new();
            for c in cells {
                *all.entry(self.cell_hash(table, c).unwrap_or_default()).or_default() += 1;
            }
            all
        });
        self.cell_hash(table, cell).and_then(|h| all.get(&h).copied()).unwrap_or(0) > 1
    }

    fn row_hash(&self, table: TableId, row: u32) -> String {
        let t = &self.doc.tables[table];
        let mut cells: Vec<usize> = (0..t.cols).filter_map(|c| t.covering(row, c)).collect();
        cells.dedup();
        let all: String = cells.into_iter().map(|c| self.cell_hash(table, c).unwrap_or_default() + " ").collect();
        sha256_hex(all.as_bytes())
    }

    /// Tables with the same surroundings, all the way out, and in each the cell that `cells` ends with.
    /// What stands above does not count here: a copy put in between must be noticed.
    fn tables_like(&self, section: usize, cells: &[usize], rings: &[Ring]) -> Vec<TableId> {
        let fits = |&inner: &TableId| {
            let mut table = inner;
            for (n, ring) in rings.iter().enumerate().rev() {
                let t = &self.doc.tables[table];
                let same = (t.rows, t.cols, t.cells.len()) == (ring.rows, ring.cols, ring.cells)
                    && cells[n] < t.cells.len()
                    && ring.printed.iter().all(|p| self.cell_hash(table, p.cell).as_deref() == Some(&p.words))
                    && ring.names.as_ref().is_none_or(|(col, h)| *col < t.cols && self.column_hash(table, *col) == *h);
                if !same {
                    return false;
                }
                match (&self.doc.paras[t.para].home, n) {
                    (Home::Cell { table: outer, cell }, 1..) if *cell == cells[n - 1] => table = *outer,
                    (Home::Body, 0) => return self.doc.paras[t.para].section == section,
                    _ => return false,
                }
            }
            false
        };
        (0..self.doc.tables.len()).filter(fits).collect()
    }

    /// The paragraph of the body that a table stands in, however deep.
    fn host(&self, mut table: TableId) -> ParaId {
        while let Home::Cell { table: outer, .. } = self.doc.paras[self.doc.tables[table].para].home {
            table = outer;
        }
        self.doc.tables[table].para
    }

    /// Are the lines around still the same ones, at the same distance?
    fn between(&self, host: ParaId, lines: &Lines, below: bool) -> bool {
        let fits = |all: &[ParaId], l: &Line| all.get(l.far).is_some_and(|&p| if l.label { sha256_hex(self.label(p).as_bytes()) } else { self.look(p) } == l.words);
        let far = lines.above.iter().map(|l| l.far + 1).max().unwrap_or(0);
        let up: Vec<ParaId> = self.lines_above(host).take(far).collect();
        // Fewer than three lines with words: that was the top of the document, and must be still.
        let top = lines.above.iter().filter(|l| up.get(l.far).is_some_and(|&p| self.worded(p))).count() < 3;
        let more = || self.lines_above(host).skip(far).any(|p| self.worded(p));
        let down: Vec<ParaId> = self.lines_below(host).take(2).collect();
        lines.above.iter().all(|l| fits(&up, l))
            && !(top && more())
            && (!lines.above.is_empty() || self.lines_above(host).next().is_none())
            && (!below || lines.below.len() == down.len() && lines.below.iter().all(|l| fits(&down, l)))
    }

    /// All words of the document before this paragraph.
    fn upto(&self, para: ParaId) -> String {
        let chain = self.chain.get_or_init(|| {
            let mut all = vec![String::new()];
            for p in &self.doc.paras {
                let next = sha256_hex(format!("{} {}", all[all.len() - 1], p.text()).as_bytes());
                all.push(next);
            }
            all
        });
        chain[para].clone()
    }

    /// `이름: 홍길동` → `이름:`
    fn label(&self, line: ParaId) -> String {
        let text = self.doc.paras[line].text();
        squeeze(text.split_inclusive([':', '：']).next().unwrap_or(""))
    }

    fn begins_like_others(&self, line: ParaId) -> bool {
        let labels = self.labels.get_or_init(|| {
            let mut all = HashMap::new();
            for &p in &self.lines {
                *all.entry(self.label(p)).or_default() += 1;
            }
            all
        });
        labels.get(&self.label(line)).copied().unwrap_or(0) > 1
    }

    fn worded(&self, para: ParaId) -> bool {
        !squeeze(&self.doc.paras[para].text()).is_empty()
    }

    fn lines_below(&self, para: ParaId) -> impl Iterator<Item = ParaId> + '_ {
        let section = self.doc.paras[para].section;
        let at = self.lines.partition_point(|&p| p <= para);
        self.lines[at..].iter().copied().take_while(move |&p| self.doc.paras[p].section == section)
    }

    fn lines_above(&self, para: ParaId) -> impl Iterator<Item = ParaId> + '_ {
        let section = self.doc.paras[para].section;
        let at = self.lines.partition_point(|&p| p < para);
        self.lines[..at].iter().rev().copied().take_while(move |&p| self.doc.paras[p].section == section)
    }

    fn all_words(&self, places: impl Iterator<Item = Option<String>>) -> String {
        sha256_hex(places.map(|h| h.unwrap_or_default() + " ").collect::<String>().as_bytes())
    }

    /// The labels of the next lines above and below (the size of a table is part of it).
    fn around(&self, para: ParaId) -> (String, String) {
        let label = |p: Option<ParaId>| p.map_or(String::new(), |p| if self.label(p).is_empty() { self.look(p) } else { self.label(p) });
        (label(self.lines_above(para).next()), label(self.lines_below(para).next()))
    }

    /// The first line with these words between these lines.
    fn spot(&self, section: usize, words: &str, lines: &Lines, alike: &Alike) -> Option<ParaId> {
        let fits = |&p: &ParaId| self.doc.paras[p].section == section && self.hash(p) == words && self.between(p, lines, true);
        let before = |p: &ParaId| alike.before.as_ref().is_none_or(|b| *b == self.upto(*p));
        self.lines.iter().copied().filter(|p| fits(p) && before(p)).next()
    }

    /// Lines between the same two lines.
    fn lines_like(&self, section: usize, above: &str, below: &str) -> Vec<ParaId> {
        let slots = self.slots.get_or_init(|| {
            let mut all: HashMap<_, Vec<ParaId>> = HashMap::new();
            for &p in &self.lines {
                let (a, b) = self.around(p);
                all.entry((self.doc.paras[p].section, a, b)).or_default().push(p);
            }
            all
        });
        slots.get(&(section, above.to_string(), below.to_string())).cloned().unwrap_or_default()
    }
}

/// What `undo` will look for, worked out in the file that was just written.
fn near(before: &Places, after: &Places, para: ParaId, steps: &[Step]) -> Near {
    let section = after.doc.paras[para].section;
    let nth = |all: &[usize], x: usize| all.iter().position(|&t| t == x).unwrap_or(0);
    let Home::Cell { table, cell } = after.doc.paras[para].home else {
        let (above, below) = after.around(para);
        let all = after.lines_like(section, &above, &below);
        let words = after.all_words(all.iter().map(|&p| Some(after.hash(p))));
        let before_it = (all.len() > 1 || after.begins_like_others(para)).then(|| after.upto(para));
        let alike = Alike { nth: nth(&all, para), of: all.len(), words, same: after.same(para), before: before_it };
        return Near::Body { lines: lines(before, after, para), alike };
    };
    let mut rings = Vec::new();
    let mut at = Some((table, cell));
    let mut host = para;
    while let Some((table, cell)) = at {
        let t = &after.doc.tables[table];
        let c = &t.cells[cell];
        let printed = |i: usize| -> Option<Printed> {
            let words = after.cell_hash(table, i)?;
            let same = before.cell_hash(table, i).as_ref() == Some(&words);
            (i != cell && same && !squeeze(&after.doc.cell_text(table, i)).is_empty()).then_some(Printed { cell: i, words })
        };
        let left = (0..c.col).rev().filter_map(|k| t.covering(c.row, k)).find_map(printed);
        let above = (0..c.row).rev().filter_map(|r| t.covering(r, c.col)).find_map(printed);
        // Rows of one name, or under one name, are no better known than rows without names.
        let vague = |l: &Printed| t.cells[l.cell].row_span > c.row_span || after.repeated(table, l.cell);
        let row = left.as_ref().is_none_or(vague).then(|| after.row_hash(table, c.row));
        let names = left.as_ref().map(|l| t.cells[l.cell].col).map(|col| (col, after.column_hash(table, col)));
        let mut both: Vec<Printed> = left.into_iter().chain(above).collect();
        both.dedup();
        rings.push(Ring { rows: t.rows, cols: t.cols, cells: t.cells.len(), printed: both, names, row });
        host = t.para;
        at = match after.doc.paras[host].home {
            Home::Cell { table, cell } => Some((table, cell)),
            _ => None,
        };
    }
    rings.reverse();
    let cells: Vec<usize> = steps.iter().map(|s| s.cell).collect();
    let all = after.tables_like(section, &cells, &rings);
    let words = after.all_words(all.iter().map(|&t| after.cell_hash(t, cell)));
    let before_it = (all.len() > 1).then(|| after.upto(host));
    let alike = Alike { nth: nth(&all, table), of: all.len(), words, same: after.same(para), before: before_it };
    Near::Cell { lines: lines(before, after, host), tables: rings, alike }
}

/// Filling adds no paragraphs, so a line has the same number before and after.
fn lines(before: &Places, after: &Places, host: ParaId) -> Lines {
    let line = |(far, p): (usize, ParaId)| {
        let label = before.hash(p) != after.hash(p);
        Line { far, words: if label { sha256_hex(after.label(p).as_bytes()) } else { after.look(p) }, label }
    };
    let up = || after.lines_above(host).enumerate();
    let mut above: Vec<Line> = up().take(1).filter(|&(_, p)| !after.worded(p)).map(line).collect();
    above.extend(up().filter(|&(_, p)| after.worded(p)).take(3).map(line));
    Lines { above, below: after.lines_below(host).take(2).enumerate().map(line).collect() }
}

fn units(para: &Para, items: usize) -> usize {
    para.items[..items].iter().filter_map(Item::ch).map(char::len_utf16).sum()
}

/// The item at which `offset` units of text have passed. Several items can share an offset
/// (objects have none): the last of them for an insertion behind a field mark is chosen by the
/// caller through the text that must follow.
fn item_at(para: &Para, offset: usize) -> Option<usize> {
    let mut at = 0;
    for (i, item) in para.items.iter().enumerate() {
        if at == offset && item.ch().is_some() {
            return Some(i);
        }
        at += item.ch().map_or(0, char::len_utf16);
    }
    (at == offset).then_some(para.items.len())
}

/// The changes of one request, from the plan and the two files around it.
pub fn changes(before: &Doc, after: &Doc, plan: &Plan, place: &dyn Fn(&str) -> String) -> Result<Vec<Change>> {
    let (x, y) = (Places::new(before), Places::new(after));
    let mut out = Vec::with_capacity(plan.edits.len());
    let mut around: HashMap<ParaId, Near> = HashMap::new();
    for (e, &owner) in plan.edits.iter().zip(&plan.owner) {
        let para = &before.paras[e.para];
        let steps = x.steps(e.para).ok_or_else(|| Error::new(Code::Failed, "고친 자리를 적지 못했습니다"))?;
        let offset = units(para, e.range.start);
        let shift: isize = plan
            .edits
            .iter()
            .filter(|o| o.para == e.para && o.range.start < e.range.start)
            .map(|o| o.text.encode_utf16().count() as isize - (units(para, o.range.end) - units(para, o.range.start)) as isize)
            .sum();
        let filled = &plan.filled[owner];
        let near = around.entry(e.para).or_insert_with(|| near(&x, &y, e.para, &steps)).clone();
        out.push(Change {
            blank: filled.id.clone(),
            label: filled.label.clone(),
            place: place(&filled.id),
            at: Where {
                section: para.section,
                steps,
                paragraph: x.index[e.para],
                offset,
                offset_after: (offset as isize + shift).max(0) as usize,
            },
            from: para.items[e.range.clone()].iter().filter_map(Item::ch).collect(),
            to: e.text.clone(),
            field: e.field.is_some_and(|(f, touched)| touched && !before.fields[f].touched),
            spot_before: x.hash(e.para),
            spot_after: y.hash(e.para),
            near,
        });
    }
    Ok(out)
}

#[derive(Debug, Serialize)]
pub struct Undone {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// (request, blank) taken back.
    pub restored: Vec<(String, String)>,
    /// (request, blank, why) left as they are.
    pub kept: Vec<(String, String, String)>,
}

/// Take back the requests that `pick` chooses, newest first, in a document that people may have
/// edited since. A place goes back only if it is surely the same place (`Near`), still reads as
/// the request left it, and then reads exactly as it did before. Everything else stays.
pub fn undo(bytes: &[u8], record: &Record, pick: &dyn Fn(&Request) -> bool) -> Result<Undone> {
    if record.format != FORMAT {
        return Err(Error::new(Code::Unsupported, format!("모르는 기록 형식입니다: {}", record.format)));
    }
    let mut out = Undone { bytes: bytes.to_vec(), restored: vec![], kept: vec![] };
    for r in record.requests.iter().rev().filter(|r| pick(r)) {
        let why = "자유롭게 고친 일은 하나씩 되돌리지 않습니다. 고치기 전 파일을 쓰세요";
        out.kept.extend(r.edits.iter().map(|s| (r.id.clone(), s.what.clone(), why.to_string())));
        let doc = crate::read(&out.bytes)?;
        let edits = take_back(&doc, r, &mut out);
        if !edits.is_empty() {
            let next = edit::apply(&out.bytes, &doc, &edits)?;
            check::require(&out.bytes, &next, &edits, &[])?;
            out.bytes = next;
        }
    }
    Ok(out)
}

const CHANGED: &str = "그 뒤에 누가 고쳤습니다";
const LOST: &str = "표나 둘레의 글이 바뀌어 같은 자리인지 확실하지 않습니다";
const ODD: &str = "기록이 서로 맞지 않습니다";

fn take_back(doc: &Doc, r: &Request, out: &mut Undone) -> Vec<Edit> {
    let places = Places::new(doc);
    let mut groups: BTreeMap<Spot, Vec<&Change>> = BTreeMap::new();
    for c in &r.changes {
        let own = c.at.steps.is_empty().then_some(c.at.paragraph);
        groups.entry((c.at.section, c.at.steps.clone(), own)).or_default().push(c);
    }
    let mut edits = Vec::new();
    let mut taken = std::collections::HashSet::new();
    for group in groups.into_values() {
        let here = find(&places, group[0]).and_then(|spot| {
            if !taken.insert(spot) {
                return Err(ODD);
            }
            reverse(&places, spot, &group)
        });
        match here {
            Ok(e) => {
                edits.extend(e);
                out.restored.extend(group.iter().map(|c| (r.id.clone(), c.blank.clone())));
            }
            Err(why) => out.kept.extend(group.iter().map(|c| (r.id.clone(), c.blank.clone(), why.to_string()))),
        }
    }
    out.restored.dedup();
    out.kept.dedup();
    edits
}

/// The place of a change today: the first paragraph of the cell, or the body paragraph.
fn find(places: &Places, c: &Change) -> std::result::Result<ParaId, &'static str> {
    let the = |all: &[usize], alike: &Alike| if all.len() == alike.of { all.get(alike.nth).copied().ok_or(ODD) } else { Err(LOST) };
    let (para, words, alike) = match &c.near {
        Near::Cell { lines, tables, alike } => {
            let cells: Vec<usize> = c.at.steps.iter().map(|s| s.cell).collect();
            if cells.is_empty() || cells.len() != tables.len() {
                return Err(ODD);
            }
            let cell = cells[cells.len() - 1];
            let all = places.tables_like(c.at.section, &cells, tables);
            let table = the(&all, alike)?;
            let host = places.host(table);
            if !places.between(host, lines, false) || alike.before.as_ref().is_some_and(|b| *b != places.upto(host)) {
                return Err(LOST);
            }
            let para = *places.doc.tables[table].cells[cell].paras.first().ok_or(ODD)?;
            if places.hash(para) != c.spot_after {
                return Err(CHANGED);
            }
            // Without a name at the left a row is only known by all of its words.
            let mut at = Some((table, cell));
            for ring in tables.iter().rev() {
                let Some((table, cell)) = at else { return Err(ODD) };
                let t = &places.doc.tables[table];
                let row = t.cells[cell].row;
                let named = ring.printed.iter().any(|p| t.cells.get(p.cell).is_some_and(|l| l.row <= row && row < l.row.saturating_add(l.row_span)));
                if (!named || ring.names.is_none()) && ring.row.is_none() || ring.row.as_ref().is_some_and(|r| *r != places.row_hash(table, row)) {
                    return Err(LOST);
                }
                at = match places.doc.paras[t.para].home {
                    Home::Cell { table, cell } => Some((table, cell)),
                    _ => None,
                };
            }
            (para, places.all_words(all.iter().map(|&t| places.cell_hash(t, cell))), alike)
        }
        Near::Body { lines, alike } => {
            if !c.at.steps.is_empty() {
                return Err(ODD);
            }
            // The place itself is looked for by the words it was left with.
            let spot = places.spot(c.at.section, &c.spot_after, lines, alike);
            let (above, below) = spot.map(|p| places.around(p)).ok_or(CHANGED)?;
            let all = places.lines_like(c.at.section, &above, &below);
            let para = the(&all, alike)?;
            if places.hash(para) != c.spot_after {
                return Err(CHANGED);
            }
            if spot != Some(para) || !places.between(para, lines, true) || alike.before.as_ref().is_some_and(|b| *b != places.upto(para)) {
                return Err(LOST);
            }
            (para, places.all_words(all.iter().map(|&p| Some(places.hash(p)))), alike)
        }
    };
    if words != alike.words || places.same(para) > alike.same {
        return Err(LOST);
    }
    Ok(para)
}

/// The edits that empty the places of one cell or line again, if that gives back the old words.
fn reverse(places: &Places, spot: ParaId, group: &[&Change]) -> std::result::Result<Vec<Edit>, &'static str> {
    let doc = places.doc;
    let paras: Vec<ParaId> = match doc.paras[spot].home {
        Home::Cell { table, cell } => doc.tables[table].cells[cell].paras.clone(),
        _ => vec![spot],
    };
    let mut edits = Vec::new();
    for c in group {
        if (&c.spot_before, &c.spot_after, &c.near) != (&group[0].spot_before, &group[0].spot_after, &group[0].near) {
            return Err(ODD);
        }
        let para = *paras.get(if c.at.steps.is_empty() { 0 } else { c.at.paragraph }).ok_or(ODD)?;
        let items = &doc.paras[para].items;
        let start = item_at(&doc.paras[para], c.at.offset_after).ok_or(ODD)?;
        let range = start..start + c.to.chars().count();
        if c.to.is_empty() && c.from.is_empty() || !items.get(range.clone()).ok_or(ODD)?.iter().map(Item::ch).eq(c.to.chars().map(Some)) {
            return Err(ODD);
        }
        // The field around exactly these words, if there is one.
        let inside = items[..start].last().and_then(|i| if let Kind::FieldStart(f) = i.kind { Some(f) } else { None });
        let field = inside.filter(|&f| doc.fields[f].end == Some((para, range.end)));
        if c.field && field.is_none() {
            return Err(LOST);
        }
        // Undo only ever empties: what comes back is a gap, a box, or the field's own guide.
        let gap = empties(&c.from);
        let guide = field.is_some_and(|f| squeeze(&doc.fields[f].guide) == squeeze(&c.from));
        if !gap && !guide {
            return Err(ODD);
        }
        edits.push(Edit { para, range, text: c.from.clone(), field: field.filter(|_| c.field).map(|f| (f, false)) });
    }
    edits.sort_by_key(|e| (e.para, e.range.start));
    if edits.windows(2).any(|w| w[0].para == w[1].para && w[1].range.start < w[0].range.end) {
        return Err(ODD);
    }
    let words = |&p: &ParaId| {
        let items = &doc.paras[p].items;
        let (mut text, mut at) = (String::new(), 0);
        for e in edits.iter().filter(|e| e.para == p) {
            text.extend(items[at..e.range.start].iter().filter_map(Item::ch));
            text += &e.text;
            at = e.range.end;
        }
        text.extend(items[at..].iter().filter_map(Item::ch));
        text
    };
    let back = paras.iter().map(words).collect::<Vec<_>>().join("\n");
    if sha256_hex(back.as_bytes()) == group[0].spot_before { Ok(edits) } else { Err(ODD) }
}
