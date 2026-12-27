//! One model for both formats: paragraphs made of items, tables made of cells.
//! Every item knows where it came from, so an edit can touch only its own bytes.
use crate::error::{Code, Error, Result};
use serde::Serialize;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Hwp,
    Hwpx,
}

pub type ParaId = usize;
pub type TableId = usize;
pub type FieldId = usize;

/// Where a paragraph lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Home {
    Body,
    Cell { table: TableId, cell: usize },
    /// Text box, header, footnote, caption …: readable, not writable yet. `place` is for people.
    /// `counted`: tables here get a number of their own (not inside a cell, group or caption).
    Other { place: &'static str, counted: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Char(char),
    /// Start of a click-here field (누름틀).
    FieldStart(FieldId),
    FieldEnd(FieldId),
    /// Another field (link, date …): `true` = its start. An end without a start here is `false`.
    OtherField(bool),
    Table(TableId),
    /// Picture, shape, equation, section setup … by its format's own name.
    Object(String),
    /// Zero-width mark inside text (highlighter, title mark).
    Mark(String),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub kind: Kind,
    /// HWPX: bytes in the section XML. HWP: UTF-16 units in PARA_TEXT.
    pub at: Range<usize>,
    /// Character shape (글자 모양) id.
    pub shape: u32,
    /// HWPX: index into the paragraph's runs.
    pub run: usize,
}

impl Item {
    pub fn ch(&self) -> Option<char> {
        match self.kind {
            Kind::Char(c) => Some(c),
            _ => None,
        }
    }
    /// Blank space of any width, but not a line break or tab.
    pub fn is_space(&self) -> bool {
        self.ch().is_some_and(is_space)
    }
}

pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{2007}' | '\u{3000}' | '\u{2002}' | '\u{2003}' | '\u{2005}' | '\u{2009}')
}

#[derive(Debug, Clone)]
pub struct Run {
    pub start_tag: Range<usize>,
    /// `<hp:run …/>`
    pub empty: bool,
    pub span: Range<usize>,
    pub shape: u32,
    /// Whole `<hp:t>…</hp:t>` elements directly in this run.
    pub texts: Vec<Range<usize>>,
}

#[derive(Debug, Clone)]
pub enum Source {
    Xml {
        span: Range<usize>,
        /// Name prefix with its colon, e.g. `hp:`.
        prefix: String,
        runs: Vec<Run>,
        lines: Option<Range<usize>>,
    },
    /// Record indexes in the section stream.
    Records { header: usize, text: Option<usize>, shapes: Option<usize>, lines: Option<usize>, ranges: Option<usize> },
}

#[derive(Debug, Clone)]
pub struct Para {
    pub section: usize,
    pub home: Home,
    pub items: Vec<Item>,
    /// Character shape of a paragraph without characters.
    pub shape: Option<u32>,
    /// Alignment, spacing … (문단 모양) and style ids, for the check and for people.
    pub para_shape: u32,
    pub style: u32,
    pub source: Source,
    /// The file holds a second spelling of this text for other readers (`<hp:switch>`): changing
    /// one of the two would make them disagree.
    pub twin: bool,
}

impl Para {
    pub fn text(&self) -> String {
        self.items.iter().filter_map(Item::ch).collect()
    }
    /// Only spaces, or nothing at all (no picture, table or field either).
    pub fn is_blank(&self) -> bool {
        self.items.iter().all(|i| match &i.kind {
            Kind::Char(c) => is_space(*c) || *c == '\n' || *c == '\t',
            Kind::Mark(_) => true,
            Kind::Object(name) => name == "secPr" || name == "secd" || name == "colPr" || name == "cold",
            _ => false,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub row: u32,
    pub col: u32,
    pub row_span: u32,
    pub col_span: u32,
    /// 1/7200 inch.
    pub width: u32,
    pub height: u32,
    /// The author locked this cell (셀 보호).
    pub locked: bool,
    pub border_fill: u32,
    pub paras: Vec<ParaId>,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub para: ParaId,
    /// Number as `rhwp export-tables` counts: every table that is not inside another one.
    pub top: Option<usize>,
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<Cell>,
    /// rows × cols: which cell covers each place, plus one; 0 = none.
    pub(crate) grid: Vec<u32>,
    /// Number among the tables of the same cell.
    pub(crate) inner: usize,
}

impl Table {
    /// The cell that covers a place, looking through merges.
    pub fn covering(&self, row: u32, col: u32) -> Option<usize> {
        if col >= self.cols {
            return None;
        }
        let at = row as usize * self.cols as usize + col as usize;
        self.grid.get(at).and_then(|&c| (c as usize).checked_sub(1))
    }

    /// Work out which cell covers which place; `left` is what all tables of a file may still use.
    pub(crate) fn index(&mut self, left: &mut usize) -> Result<()> {
        let size = self.rows as usize * self.cols as usize;
        if size > *left {
            return Err(Error::new(Code::TooLarge, "표가 너무 큽니다"));
        }
        // Cells that all claim the same places would keep us busy without needing any space.
        let area = |c: &Cell| c.row_span.min(self.rows) as usize * c.col_span.min(self.cols) as usize;
        let claimed = self.cells.iter().fold(0usize, |n, c| n.saturating_add(area(c)));
        if claimed > size.saturating_mul(4).max(1 << 16) {
            return Err(Error::broken("표의 칸들이 서로 겹칩니다"));
        }
        *left -= size;
        self.grid = vec![0; size];
        for (n, c) in self.cells.iter().enumerate() {
            for row in c.row..c.row.saturating_add(c.row_span).min(self.rows) {
                for col in c.col..c.col.saturating_add(c.col_span).min(self.cols) {
                    let at = &mut self.grid[row as usize * self.cols as usize + col as usize];
                    if *at == 0 {
                        *at = n as u32 + 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// Outside the table's size, or under a merge of another cell: nobody can see it.
    pub fn hidden(&self, cell: usize) -> bool {
        let c = &self.cells[cell];
        c.row >= self.rows || self.covering(c.row, c.col) != Some(cell)
    }
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    /// The grey words shown until somebody types.
    pub guide: String,
    /// Somebody has typed here.
    pub touched: bool,
    /// (paragraph, item index) of the two marks.
    pub start: (ParaId, usize),
    pub end: Option<(ParaId, usize)>,
    /// HWPX: the value of the `dirty` attribute. HWP: the control record's index and its section.
    pub(crate) mark: FieldMark,
}

#[derive(Debug, Clone)]
pub(crate) enum FieldMark {
    Xml { start_tag: Range<usize> },
    Record(usize),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shape {
    pub underline: bool,
    /// 1/100 point.
    pub size: u32,
}

/// Border style (테두리/배경).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Border {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
    /// A diagonal line: the cell is struck out.
    pub crossed: bool,
}

/// What one file may hold; far above real documents.
pub const MAX_ITEMS: usize = 4_000_000;
pub const MAX_PARAS: usize = 1_000_000;
pub const MAX_GRID: usize = 4_000_000;

#[derive(Debug, Clone)]
pub struct Doc {
    pub format: Format,
    pub sha256: String,
    pub sections: usize,
    /// In reading order; a table's cells come right after the paragraph that holds the table.
    pub paras: Vec<Para>,
    pub tables: Vec<Table>,
    pub fields: Vec<Field>,
    /// Character shapes by id.
    pub shapes: Vec<Shape>,
    /// Border styles by id.
    pub borders: Vec<Border>,
    /// Why this file must not be changed at all, if so.
    pub locked: Option<String>,
}

impl Doc {
    pub fn cell_text(&self, table: TableId, cell: usize) -> String {
        let c = &self.tables[table].cells[cell];
        let lines: Vec<String> = c.paras.iter().map(|&p| self.words(p)).collect();
        lines.join("\n")
    }

    /// The words of a paragraph without the grey guide of fields nobody has filled.
    pub fn words(&self, para: ParaId) -> String {
        let p = &self.paras[para];
        let mut out = String::new();
        let mut i = 0;
        while i < p.items.len() {
            if let Kind::FieldStart(f) = p.items[i].kind
                && !self.fields[f].touched
                && let Some((q, end)) = self.fields[f].end
                && q == para
                && end > i
            {
                let inside: String = p.items[i..end].iter().filter_map(Item::ch).collect();
                if inside.trim() == self.fields[f].guide.trim() {
                    i = end;
                    continue;
                }
            }
            out.extend(p.items[i].ch());
            i += 1;
        }
        out
    }

    /// Nothing written in the cell: no words, picture, field or inner table.
    pub fn cell_is_blank(&self, table: TableId, cell: usize) -> bool {
        self.tables[table].cells[cell].paras.iter().all(|&p| self.paras[p].is_blank())
    }

    /// `table 0 r1 c1 > table 0`: how to get to an inner table; empty for a table with a number.
    pub fn table_path(&self, table: TableId) -> String {
        if self.tables[table].top.is_some() {
            return String::new();
        }
        let para = self.tables[table].para;
        match self.paras[para].home {
            Home::Body => String::new(),
            Home::Other { place, .. } => place.to_string(),
            Home::Cell { table: outer, cell } => {
                let c = &self.tables[outer].cells[cell];
                let inner = self.tables[table].inner;
                let head = match self.tables[outer].top {
                    Some(n) => format!("table {n}"),
                    None => self.table_path(outer),
                };
                format!("{head} r{} c{} > table {inner}", c.row, c.col)
            }
        }
    }

    /// The place of a paragraph, followed outwards: is it inside a text box, header, …?
    pub fn outside_body(&self, para: ParaId) -> Option<&'static str> {
        let mut p = para;
        loop {
            match self.paras[p].home {
                Home::Body => return None,
                Home::Other { place, .. } => return Some(place),
                Home::Cell { table, .. } => p = self.tables[table].para,
            }
        }
    }
}

/// `Clickhere:set:66:Direction:wstring:23:이곳을 …HelpState:wstring:0:  ` → the guide text.
pub(crate) fn guide_from_command(command: &str) -> String {
    let Some(i) = command.find("Direction:wstring:") else { return String::new() };
    let rest = &command[i + "Direction:wstring:".len()..];
    let Some((n, text)) = rest.split_once(':') else { return String::new() };
    let n: usize = n.parse().unwrap_or(0);
    let units: Vec<u16> = text.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units).trim_end().to_string()
}
