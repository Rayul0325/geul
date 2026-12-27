//! Reads the HWPX package into the model.
use crate::doc::*;
use crate::error::{Code, Error, Result};
use crate::inflate::Budget;
use crate::xml::{self, Event, Scanner, attr, local};
use crate::zip::Archive;
use std::collections::HashMap;
use std::ops::Range;

const MAX_DEPTH: usize = 512;

/// `Contents/section3.xml` → 3
fn section_number(name: &str) -> Option<usize> {
    name.strip_prefix("Contents/section")?.strip_suffix(".xml")?.parse().ok()
}

/// Section entry names in reading order.
pub fn section_names(zip: &Archive) -> Vec<String> {
    let mut names: Vec<(usize, String)> =
        zip.entries.iter().filter_map(|e| Some((section_number(&e.name)?, e.name.clone()))).collect();
    names.sort();
    names.into_iter().map(|(_, n)| n).collect()
}

pub fn utf8(bytes: Vec<u8>, what: &str) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::broken(format!("{what}의 글자 방식이 UTF-8이 아닙니다")))
}

pub fn read(bytes: &[u8]) -> Result<Doc> {
    let zip = Archive::open(bytes)?;
    let mut budget = Budget::default();
    if let Some(m) = zip.find("META-INF/manifest.xml") {
        let m = zip.read(m, &mut budget)?;
        if String::from_utf8_lossy(&m).to_ascii_lowercase().contains("encryption-data") {
            return Err(Error::new(Code::Unsupported, "암호가 걸린 문서입니다"));
        }
    }
    let names = section_names(&zip);
    if names.is_empty() {
        return Err(Error::broken("본문이 없습니다"));
    }
    let mut doc = Doc {
        format: Format::Hwpx,
        sha256: crate::sha256_hex(bytes),
        sections: names.len(),
        paras: vec![],
        tables: vec![],
        fields: vec![],
        shapes: vec![],
        borders: vec![],
        locked: None,
    };
    if let Some(h) = zip.find("Contents/header.xml") {
        let h = utf8(zip.read(h, &mut budget)?, "header.xml")?;
        read_header(&h, &mut doc)?;
    }
    let mut items = 0;
    for (i, name) in names.iter().enumerate() {
        let entry = zip.find(name).expect("listed above");
        let src = utf8(zip.read(entry, &mut budget)?, name)?;
        Reader::new(&src, i, &mut doc, &mut items).run()?;
    }
    finish(&mut doc)?;
    Ok(doc)
}

/// After reading: table numbers, inner numbers and which cell covers which place.
pub(crate) fn finish(doc: &mut Doc) -> Result<()> {
    let (mut top, mut grid) = (0, MAX_GRID);
    let mut inner: HashMap<(TableId, usize), usize> = HashMap::new();
    for t in 0..doc.tables.len() {
        doc.tables[t].index(&mut grid)?;
        match doc.paras[doc.tables[t].para].home {
            Home::Body | Home::Other { counted: true, .. } => {
                doc.tables[t].top = Some(top);
                top += 1;
            }
            Home::Cell { table, cell } => {
                let n = inner.entry((table, cell)).or_default();
                doc.tables[t].inner = *n;
                *n += 1;
            }
            Home::Other { .. } => {}
        }
    }
    Ok(())
}

fn put<T: Clone + Default>(list: &mut Vec<T>, id: usize, value: T) {
    if id < 1 << 16 {
        if list.len() <= id {
            list.resize(id + 1, T::default());
        }
        list[id] = value;
    }
}

fn read_header(src: &str, doc: &mut Doc) -> Result<()> {
    let mut scan = Scanner::new(src);
    let (mut shape, mut border) = (None::<(usize, Shape)>, None::<(usize, Border)>);
    let num = |span: &Range<usize>, name: &str| attr(src, span, name).and_then(|v| v.parse::<usize>().ok());
    while let Some(ev) = scan.next()? {
        match ev {
            Event::Start { name, span, empty } => match local(name) {
                "charPr" => {
                    let s = Shape { underline: false, size: num(&span, "height").unwrap_or(1000) as u32 };
                    shape = num(&span, "id").map(|id| (id, s));
                }
                "underline" => {
                    if let Some((_, s)) = &mut shape {
                        s.underline = attr(src, &span, "type").is_some_and(|t| t != "NONE");
                    }
                }
                "borderFill" => border = num(&span, "id").map(|id| (id, Border::default())),
                side @ ("leftBorder" | "rightBorder" | "topBorder" | "bottomBorder" | "slash" | "backSlash") => {
                    if let Some((_, b)) = &mut border
                        && attr(src, &span, "type").is_some_and(|t| t != "NONE")
                    {
                        match side {
                            "leftBorder" => b.left = true,
                            "rightBorder" => b.right = true,
                            "topBorder" => b.top = true,
                            "bottomBorder" => b.bottom = true,
                            _ => b.crossed = true,
                        }
                    }
                }
                "trackChange" if !empty || attr(src, &span, "id").is_some() => {
                    doc.locked = Some("변경 추적이 든 문서입니다".into());
                }
                _ => {}
            },
            Event::End { name, .. } => match local(name) {
                "charPr" => {
                    if let Some((id, s)) = shape.take() {
                        put(&mut doc.shapes, id, s);
                    }
                }
                "borderFill" => {
                    if let Some((id, n)) = border.take() {
                        put(&mut doc.borders, id, n);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    Ok(())
}

/// What the scanner is inside of.
enum Frame {
    Para(ParaId),
    /// Run index in the innermost paragraph.
    Run,
    /// `<hp:t>` and where it started.
    Text(usize),
    /// `<hp:ctrl>` and where it started; the items it added start at this index.
    Ctrl { start: usize, first_item: usize },
    /// A run child that is kept as one item (picture, shape …).
    Object { item: usize },
    Table { id: TableId, item: usize },
    Cell,
    /// Paragraphs inside belong to this place.
    Place,
    FieldStart,
    /// `<hp:case>`: another spelling of what `<hp:default>` says.
    Skipped,
    Lines(usize),
    Default,
    Plain,
}

struct Reader<'a, 'd> {
    src: &'a str,
    section: usize,
    doc: &'d mut Doc,
    frames: Vec<(&'a str, Frame)>,
    homes: Vec<Home>,
    paras: Vec<ParaId>,
    skipped: usize,
    /// Depth inside `<hp:default>`: text that is spelled a second time in `<hp:case>`.
    twins: usize,
    /// Characters and objects so far, over all sections.
    items: &'d mut usize,
    /// Field ids of this section still waiting for their end mark.
    open_fields: HashMap<String, FieldId>,
}

/// Words for people: where a paragraph outside the body stands.
fn place_name(local: &str) -> &'static str {
    match local {
        "header" => "머리말",
        "footer" => "꼬리말",
        "footNote" => "각주",
        "endNote" => "미주",
        "hiddenComment" => "숨은 설명",
        "caption" => "표나 그림의 설명",
        "fieldBegin" => "메모",
        "secPr" => "구역 설정",
        _ => "글상자",
    }
}

impl<'a, 'd> Reader<'a, 'd> {
    fn new(src: &'a str, section: usize, doc: &'d mut Doc, items: &'d mut usize) -> Self {
        Reader {
            src,
            section,
            doc,
            frames: vec![],
            homes: vec![Home::Body],
            paras: vec![],
            skipped: 0,
            twins: 0,
            items,
            open_fields: HashMap::new(),
        }
    }

    fn num(&self, span: &Range<usize>, name: &str) -> u32 {
        attr(self.src, span, name).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0).clamp(0, u32::MAX as i64) as u32
    }

    fn para(&mut self) -> Option<&mut Para> {
        self.paras.last().map(|&p| &mut self.doc.paras[p])
    }

    fn runs(para: &mut Para) -> &mut Vec<Run> {
        match &mut para.source {
            Source::Xml { runs, .. } => runs,
            Source::Records { .. } => unreachable!("HWPX paragraph"),
        }
    }

    fn push_item(&mut self, kind: Kind, at: Range<usize>) -> usize {
        let Some(para) = self.para() else { return 0 };
        let runs = Self::runs(para);
        let (run, shape) = (runs.len().saturating_sub(1), runs.last().map_or(0, |r| r.shape));
        para.items.push(Item { kind, at, shape, run });
        let last = para.items.len() - 1;
        *self.items += 1;
        last
    }

    fn run(mut self) -> Result<()> {
        let mut scan = Scanner::new(self.src);
        while let Some(ev) = scan.next()? {
            if *self.items > MAX_ITEMS || self.doc.paras.len() > MAX_PARAS {
                return Err(Error::new(Code::TooLarge, "글이 너무 많습니다"));
            }
            match ev {
                Event::Start { name, span, empty } => {
                    if self.frames.len() >= MAX_DEPTH {
                        return Err(Error::new(Code::TooLarge, "문서 구조가 너무 깊습니다"));
                    }
                    let frame = self.open(name, &span, empty);
                    if empty {
                        self.close(frame, &span)?;
                    } else {
                        self.frames.push((name, frame));
                    }
                }
                Event::End { name, span } => {
                    let Some((opened, frame)) = self.frames.pop() else {
                        return Err(Error::broken("XML의 짝이 맞지 않습니다"));
                    };
                    if opened != name {
                        return Err(Error::broken("XML의 짝이 맞지 않습니다"));
                    }
                    self.close(frame, &span)?;
                }
                Event::Text { span } => {
                    if span.len() > MAX_ITEMS * 8 {
                        return Err(Error::new(Code::TooLarge, "글이 너무 많습니다"));
                    }
                    if self.skipped == 0 && matches!(self.frames.last(), Some((_, Frame::Text(_)))) {
                        self.text(span);
                    }
                }
                Event::Other => {}
            }
        }
        if self.frames.is_empty() { Ok(()) } else { Err(Error::broken("XML이 중간에 끝났습니다")) }
    }

    fn text(&mut self, span: Range<usize>) {
        let mut i = span.start;
        while i < span.end && *self.items <= MAX_ITEMS {
            let c = self.src[i..].chars().next().expect("inside the text");
            let (c, n) = match (c == '&').then(|| xml::entity(&self.src[i..span.end])).flatten() {
                Some(e) => e,
                None => (c, c.len_utf8()),
            };
            self.push_item(Kind::Char(c), i..i + n);
            i += n;
        }
    }

    fn open(&mut self, name: &'a str, span: &Range<usize>, empty: bool) -> Frame {
        let (prefix, local) = xml::split_name(name);
        if self.skipped > 0 || local == "case" {
            self.skipped += 1;
            return Frame::Skipped;
        }
        if local == "default" {
            self.twins += 1;
            return Frame::Default;
        }
        // <hp:switch>/<hp:default> are transparent: look at the element around them.
        let parent = self.frames.iter().rev().map(|(_, f)| f).find(|f| !matches!(f, Frame::Plain | Frame::Default));
        match (parent, local) {
            (_, "p") => {
                let id = self.doc.paras.len();
                self.doc.paras.push(Para {
                    section: self.section,
                    home: self.homes.last().expect("body at least").clone(),
                    items: vec![],
                    shape: None,
                    para_shape: self.num(span, "paraPrIDRef"),
                    style: self.num(span, "styleIDRef"),
                    source: Source::Xml { span: span.clone(), prefix: prefix.to_string(), runs: vec![], lines: None },
                    twin: self.twins > 0,
                });
                if let Some(Home::Cell { table, cell }) = self.homes.last() {
                    self.doc.tables[*table].cells[*cell].paras.push(id);
                }
                self.paras.push(id);
                Frame::Para(id)
            }
            (Some(Frame::Para(_)), "run") => {
                let shape = self.num(span, "charPrIDRef");
                let run = Run { start_tag: span.clone(), empty, span: span.clone(), shape, texts: vec![] };
                if let Some(p) = self.para() {
                    p.shape.get_or_insert(shape);
                    Self::runs(p).push(run);
                }
                Frame::Run
            }
            (Some(Frame::Para(_)), "linesegarray") => Frame::Lines(span.start),
            (Some(Frame::Run), "t") => Frame::Text(span.start),
            (Some(Frame::Text(_)), _) => {
                let kind = match local {
                    "tab" => Kind::Char('\t'),
                    "lineBreak" | "columnBreak" => Kind::Char('\n'),
                    "nbSpace" => Kind::Char('\u{a0}'),
                    "fwSpace" => Kind::Char('\u{2007}'),
                    "hyphen" | "hypen" => Kind::Char('\u{ad}'),
                    other => {
                        if other.starts_with("insert") || other.starts_with("delete") {
                            self.doc.locked = Some("변경 추적이 든 문서입니다".into());
                        }
                        Kind::Mark(other.to_string())
                    }
                };
                self.push_item(kind, span.clone());
                Frame::Plain
            }
            (Some(Frame::Run), "ctrl") => {
                let first_item = self.para().map_or(0, |p| p.items.len());
                Frame::Ctrl { start: span.start, first_item }
            }
            (Some(Frame::Run), "tbl") => self.open_table(span),
            (Some(Frame::Run), "secPr") => {
                self.push_item(Kind::Object("secPr".into()), span.clone());
                self.push_home("secPr"); // some files keep a header or footer in here
                Frame::Object { item: self.last_item() }
            }
            (Some(Frame::Run), _) if local != "switch" && local != "default" => {
                self.push_item(Kind::Object(local.to_string()), span.clone());
                self.push_home(local);
                Frame::Object { item: self.last_item() }
            }
            (Some(Frame::Ctrl { .. }), "fieldBegin") => self.open_field(span),
            (Some(Frame::Ctrl { .. }), "fieldEnd") => {
                let id = attr(self.src, span, "beginIDRef").unwrap_or_default();
                let field = self.open_fields.remove(&id);
                let item = self.push_item(field.map_or(Kind::OtherField(false), Kind::FieldEnd), span.clone());
                if let (Some(f), Some(&p)) = (field, self.paras.last()) {
                    self.doc.fields[f].end = Some((p, item));
                }
                Frame::Plain
            }
            (Some(Frame::Ctrl { .. }), _) if local != "switch" && local != "default" => {
                self.push_item(Kind::Object(local.to_string()), span.clone());
                self.push_home(local);
                Frame::Place
            }
            (Some(Frame::FieldStart), "stringParam") => Frame::Plain,
            (Some(Frame::Table { id, .. }), "tc") => {
                let table = *id;
                let cell = Cell {
                    row_span: 1,
                    col_span: 1,
                    locked: attr(self.src, span, "protect").is_some_and(|v| v == "1" || v == "true"),
                    border_fill: self.num(span, "borderFillIDRef"),
                    ..Cell::default()
                };
                self.doc.tables[table].cells.push(cell);
                let cell = self.doc.tables[table].cells.len() - 1;
                self.homes.push(Home::Cell { table, cell });
                Frame::Cell
            }
            (Some(Frame::Table { .. }), "caption") => {
                self.push_home(local);
                Frame::Place
            }
            (Some(Frame::Cell), "cellAddr" | "cellSpan" | "cellSz") => {
                let v = |n| self.num(span, n);
                let (a, b, s) = match local {
                    "cellAddr" => (v("rowAddr"), v("colAddr"), 0),
                    "cellSpan" => (v("rowSpan"), v("colSpan"), 1),
                    _ => (v("width"), v("height"), 2),
                };
                if let Some(Home::Cell { table, cell }) = self.homes.last() {
                    let c = &mut self.doc.tables[*table].cells[*cell];
                    match s {
                        0 => (c.row, c.col) = (a, b),
                        1 => (c.row_span, c.col_span) = (a.max(1), b.max(1)),
                        _ => (c.width, c.height) = (a, b),
                    }
                }
                Frame::Plain
            }
            _ => Frame::Plain,
        }
    }

    fn push_home(&mut self, local: &str) {
        let inside = matches!(self.homes.last(), Some(Home::Body | Home::Other { counted: true, .. }));
        let counted = inside && !matches!(local, "container" | "caption" | "fieldBegin" | "hiddenComment" | "secPr");
        self.homes.push(Home::Other { place: place_name(local), counted });
    }

    fn last_item(&self) -> usize {
        self.paras.last().map_or(0, |&p| self.doc.paras[p].items.len().saturating_sub(1))
    }

    fn open_table(&mut self, span: &Range<usize>) -> Frame {
        let id = self.doc.tables.len();
        let para = *self.paras.last().expect("a run is inside a paragraph");
        let (rows, cols) = (self.num(span, "rowCnt"), self.num(span, "colCnt"));
        self.doc.tables.push(Table { para, top: None, rows, cols, cells: vec![], grid: vec![], inner: 0 });
        let item = self.push_item(Kind::Table(id), span.clone());
        Frame::Table { id, item }
    }

    fn open_field(&mut self, span: &Range<usize>) -> Frame {
        let click = attr(self.src, span, "type").is_some_and(|t| t == "CLICK_HERE");
        let para = *self.paras.last().expect("a control is inside a paragraph");
        if click {
            let f = self.doc.fields.len();
            let item = self.push_item(Kind::FieldStart(f), span.clone());
            self.doc.fields.push(Field {
                name: attr(self.src, span, "name").unwrap_or_default(),
                guide: String::new(),
                touched: attr(self.src, span, "dirty").is_some_and(|v| v == "1" || v == "true"),
                start: (para, item),
                end: None,
                mark: FieldMark::Xml { start_tag: span.clone() },
            });
            self.open_fields.insert(attr(self.src, span, "id").unwrap_or_default(), f);
        } else {
            self.push_item(Kind::OtherField(true), span.clone());
        }
        self.push_home("fieldBegin");
        Frame::FieldStart
    }

    fn close(&mut self, frame: Frame, tag: &Range<usize>) -> Result<()> {
        let end = tag.end;
        match frame {
            Frame::Skipped => self.skipped -= 1,
            Frame::Para(id) => {
                if let Source::Xml { span, .. } = &mut self.doc.paras[id].source {
                    span.end = end;
                }
                self.paras.pop();
            }
            Frame::Run => {
                if let Some(p) = self.para()
                    && let Some(r) = Self::runs(p).last_mut()
                {
                    r.span.end = end;
                }
            }
            Frame::Text(start) => {
                if let Some(p) = self.para()
                    && let Some(r) = Self::runs(p).last_mut()
                {
                    r.texts.push(start..end);
                }
            }
            Frame::Lines(start) => {
                if let Some(p) = self.para()
                    && let Source::Xml { lines, .. } = &mut p.source
                {
                    *lines = Some(start..end);
                }
            }
            // Everything a control holds is reported at the control's own span: text can only be
            // put before or after the whole element.
            Frame::Ctrl { start, first_item } => {
                if let Some(p) = self.para() {
                    for i in &mut p.items[first_item..] {
                        i.at = start..end;
                    }
                }
            }
            Frame::Object { item } => {
                if let Some(p) = self.para() {
                    p.items[item].at.end = end;
                }
                self.homes.pop();
            }
            Frame::Table { item, .. } => {
                if let Some(p) = self.para() {
                    p.items[item].at.end = end;
                }
            }
            Frame::Cell | Frame::Place => {
                self.homes.pop();
            }
            Frame::FieldStart => {
                self.homes.pop();
                let f = self.para().and_then(|p| match p.items.last() {
                    Some(Item { kind: Kind::FieldStart(f), at, .. }) => Some((*f, at.start)),
                    _ => None,
                });
                if let Some((f, start)) = f {
                    self.doc.fields[f].guide = field_guide(self.src, start..end)?;
                }
            }
            Frame::Default => self.twins -= 1,
            Frame::Plain => {}
        }
        Ok(())
    }
}

/// The guide text: parameter `Direction`, else the one inside `Command`.
fn field_guide(src: &str, span: Range<usize>) -> Result<String> {
    let mut scan = Scanner::new(&src[span.clone()]);
    let (mut current, mut command, mut direction) = (String::new(), String::new(), None::<String>);
    while let Some(ev) = scan.next()? {
        match ev {
            Event::Start { name, span: s, empty } if local(name) == "stringParam" && !empty => {
                current = attr(&src[span.clone()], &s, "name").unwrap_or_default();
            }
            Event::End { .. } => current.clear(),
            Event::Text { span: s } => {
                let text = xml::unescape(&src[span.start + s.start..span.start + s.end]);
                match current.as_str() {
                    "Direction" => direction = Some(text),
                    "Command" => command = text,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(direction.map_or_else(|| guide_from_command(&command), |d| d.trim_end().to_string()))
}
