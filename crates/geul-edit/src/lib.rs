//! Changing a document in one go. Places are named by the numbers that `outline` showed for the
//! document as it was; they do not shift while the list of changes is worked off.
//!
//! Nothing here believes the engine's "ok": after every step the document is read again for what the
//! step should have done, and at the end for what it should not have done, in memory and in the file.
pub mod census;
pub mod look;
pub mod ops;
mod steps;
mod summary;

pub use steps::Image;

use rhwp::document_core::DocumentCore;
use rhwp::model::control::Control;
use rhwp::model::document::Document;
use rhwp::model::paragraph::Paragraph;
use rhwp::model::table::Table;
use std::collections::{HashMap, HashSet};

pub use ops::Op;
pub type Say<T> = Result<T, String>;

/// The look that new neighbours of a paragraph take: the one it had when the document was opened.
#[derive(Clone)]
struct Base {
    para: u16,
    style: u8,
    letters: u32,
}

#[derive(Clone)]
struct Grid {
    /// The paragraph that holds the table, and which of its tables it is.
    host: u32,
    nth: usize,
    /// For each row and column now: its number when the table was first seen; none = new. A row that
    /// was split is two rows with one number.
    rows: Vec<Option<u16>>,
    cols: Vec<Option<u16>>,
}

/// Where something is now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    sec: usize,
    para: usize,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellSpot {
    host: Spot,
    ctrl: usize,
    row: u16,
    col: u16,
    /// Index in the table's list of cells.
    index: usize,
}
#[derive(Clone, Debug)]
pub(crate) enum Place {
    Para(u32),
    Table(usize),
    Cell(usize, u16, u16),
}

pub struct Session {
    core: DocumentCore,
    /// The key of every body paragraph, section by section, in step with the document.
    keys: Vec<Vec<u32>>,
    base: HashMap<u32, Base>,
    grids: Vec<Option<Grid>>,
    names: HashMap<String, Place>,
    next: u32,
    /// How many paragraphs there were: `p1` to `p<first>`.
    first: u32,
    /// A new, empty document: the first thing put in takes the empty first line.
    fresh: bool,
    /// The empty line that a table at the very end left behind: the next thing at the end takes it.
    tail: Option<u32>,
    /// Paragraphs, and cells of tables (by first numbers), that a step was allowed to change.
    touched: HashSet<u32>,
    touched_tables: HashSet<usize>,
    touched_cells: HashSet<(usize, u16, u16)>,
    gone: HashSet<u32>,
    /// What every paragraph and cell was at the beginning.
    was: HashMap<u32, String>,
    was_cells: HashMap<(usize, u16, u16), String>,
    was_texts: Vec<String>,
    /// The paragraphs that hold tables, without the cells; and those where only cells may change.
    was_frames: HashMap<u32, String>,
    reframed: HashSet<u32>,
    /// The look that most of the text has: for the cells of new tables.
    usual: Base,
    /// The file as it came.
    bytes: Option<Vec<u8>>,
    /// Whether a step takes things away on purpose.
    removes: bool,
    pub done: Vec<Done>,
    pub notes: Vec<String>,
}

/// One step, for the answer and the record.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Done {
    pub n: usize,
    pub what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Hwp,
    Hwpx,
}

impl Session {
    pub fn open(bytes: &[u8]) -> Say<Session> {
        let mut s = Session::of(DocumentCore::from_bytes(bytes).map_err(|e| e.to_string())?, false);
        s.bytes = Some(bytes.to_vec());
        Ok(s)
    }

    pub fn blank() -> Say<Session> {
        let mut core = DocumentCore::new_empty();
        core.create_blank_document_native().map_err(|e| e.to_string())?;
        summary::nobody(core.document_mut());
        Ok(Session::of(core, true))
    }

    fn of(core: DocumentCore, fresh: bool) -> Session {
        let mut s = Session {
            core,
            keys: vec![],
            base: HashMap::new(),
            grids: vec![],
            names: HashMap::new(),
            next: 1,
            first: 0,
            fresh,
            tail: None,
            touched: HashSet::new(),
            touched_tables: HashSet::new(),
            touched_cells: HashSet::new(),
            gone: HashSet::new(),
            was: HashMap::new(),
            was_cells: HashMap::new(),
            was_texts: vec![],
            was_frames: HashMap::new(),
            reframed: HashSet::new(),
            usual: Base { para: 0, style: 0, letters: 0 },
            bytes: None,
            removes: false,
            done: vec![],
            notes: vec![],
        };
        let doc = s.core.document();
        let mut weight: HashMap<(u16, u8, u32), usize> = HashMap::new();
        for section in &doc.sections {
            let mut keys = Vec::with_capacity(section.paragraphs.len());
            for p in &section.paragraphs {
                let key = s.next;
                s.next += 1;
                keys.push(key);
                s.base.insert(key, base_of(p));
                s.was.insert(key, look::paragraph(doc, p));
                if tables(p).next().is_some() {
                    s.was_frames.insert(key, look::around_tables(doc, p));
                }
                *weight.entry((p.para_shape_id, p.style_id, look::shape_at(p, 0))).or_default() += p.text.chars().count() + 1;
                for (nth, t) in tables(p).enumerate() {
                    let number = s.grids.len();
                    s.grids.push(Some(Grid { host: key, nth, rows: (1..=t.row_count).map(Some).collect(), cols: (1..=t.col_count).map(Some).collect() }));
                    for c in &t.cells {
                        s.was_cells.insert((number, c.row + 1, c.col + 1), look::cell(doc, c));
                    }
                }
            }
            s.keys.push(keys);
        }
        s.first = s.next - 1;
        let plain = |id: u16| look::para_shape(doc, id).is_none_or(|p| p.head_type == rhwp::model::style::HeadType::None);
        let most = weight.iter().filter(|(k, _)| plain(k.0)).max_by_key(|(k, n)| (**n, std::cmp::Reverse(**k)));
        if let Some(((para, style, letters), _)) = most {
            s.usual = Base { para: *para, style: *style, letters: *letters };
        }
        s.was_texts = look::texts(doc);
        s
    }

    pub fn document(&self) -> &Document {
        self.core.document()
    }
    pub fn pages(&self) -> u32 {
        self.core.page_count()
    }

    /// The document as the engine writes it, nothing changed; every part that `like` (all, if there
    /// is none) had to write anew is written anew, not copied.
    pub fn plain(&mut self, kind: Kind, like: Option<&Document>) -> Say<Vec<u8>> {
        let doc = self.core.document_mut();
        for (i, s) in doc.sections.iter_mut().enumerate() {
            if like.is_none_or(|l| l.sections.get(i).is_none_or(|x| x.raw_stream.is_none())) {
                s.raw_stream = None;
            }
        }
        if like.is_none_or(|l| l.doc_info.raw_stream.is_none()) {
            doc.doc_info.raw_stream = None;
        }
        match kind {
            Kind::Hwp => self.core.export_hwp_native(),
            Kind::Hwpx => self.core.export_hwpx_native(),
        }
        .map_err(|e| e.to_string())
    }

    // ---------------------------------------------------------------- places

    fn spot(&self, key: u32) -> Say<Spot> {
        for (sec, keys) in self.keys.iter().enumerate() {
            if let Some(para) = keys.iter().position(|k| *k == key) {
                return Ok(Spot { sec, para });
            }
        }
        Err("앞의 단계에서 이미 지운 문단입니다".into())
    }
    fn para(&self, s: Spot) -> &Paragraph {
        &self.core.document().sections[s.sec].paragraphs[s.para]
    }
    /// `p12`, `t2`, `t2r3c1`, a name given with `as`, `name.r3c1`.
    fn place(&self, word: &str) -> Say<Place> {
        let word = word.trim();
        let unknown = || format!("「{word}」라는 자리가 없습니다. doc.outline이 준 번호(p3, t1, t1r2c3)나 앞 단계에서 as로 붙인 이름을 씁니다");
        if let Some(p) = self.names.get(word) {
            return Ok(p.clone());
        }
        if let Some(n) = word.strip_prefix('p').and_then(|n| n.parse::<u32>().ok()) {
            return if (1..=self.first).contains(&n) { Ok(Place::Para(n)) } else { Err(unknown()) };
        }
        let (table, cell) = match word.rsplit_once('.') {
            Some((t, c)) => (t, Some(c)),
            None => match word.find('r') {
                Some(i) if word.starts_with('t') && word[1..i].parse::<usize>().is_ok() => (&word[..i], Some(&word[i..])),
                _ => (word, None),
            },
        };
        let number = match self.names.get(table) {
            Some(Place::Table(t)) => *t,
            Some(_) => return Err(unknown()),
            None => match table.strip_prefix('t').and_then(|n| n.parse::<usize>().ok()) {
                Some(n) if n >= 1 && n <= self.grids.len() && self.was_cells.keys().any(|k| k.0 == n - 1) => n - 1,
                _ => return Err(unknown()),
            },
        };
        let Some(cell) = cell else { return Ok(Place::Table(number)) };
        let (r, c) = cell.strip_prefix('r').and_then(|x| x.split_once('c')).ok_or_else(unknown)?;
        match (r.parse(), c.parse()) {
            (Ok(r), Ok(c)) => Ok(Place::Cell(number, r, c)),
            _ => Err(unknown()),
        }
    }
    fn grid(&self, table: usize) -> Say<(&Grid, Spot, usize, &Table)> {
        let grid = self.grids[table].as_ref().ok_or("앞의 단계에서 이미 지운 표입니다")?;
        let host = self.spot(grid.host)?;
        let controls = &self.para(host).controls;
        let ctrl = controls.iter().enumerate().filter(|(_, c)| matches!(c, Control::Table(_))).nth(grid.nth).map(|x| x.0).ok_or("표를 찾지 못했습니다")?;
        let Control::Table(t) = &controls[ctrl] else { unreachable!("filtered") };
        if (t.row_count as usize, t.col_count as usize) != (grid.rows.len(), grid.cols.len()) {
            return Err(format!("표의 크기가 {}×{}이어야 하는데 {}×{}입니다", grid.rows.len(), grid.cols.len(), t.row_count, t.col_count));
        }
        Ok((grid, host, ctrl, t))
    }
    /// The row now that was row `n` when the table was first seen.
    fn row(&self, table: usize, n: u16) -> Say<u16> {
        let (g, ..) = self.grid(table)?;
        g.rows.iter().position(|r| *r == Some(n)).map(|r| r as u16).ok_or_else(|| format!("표에 {n}번째 줄이 없습니다 (처음 본 번호로 적습니다)"))
    }
    fn col(&self, table: usize, n: u16) -> Say<u16> {
        let (g, ..) = self.grid(table)?;
        g.cols.iter().position(|r| *r == Some(n)).map(|r| r as u16).ok_or_else(|| format!("표에 {n}번째 칸이 없습니다 (처음 본 번호로 적습니다)"))
    }
    fn cell(&self, table: usize, r: u16, c: u16) -> Say<CellSpot> {
        let (row, col) = (self.row(table, r)?, self.col(table, c)?);
        self.cell_now(table, row, col).map_err(|e| format!("r{r}c{c}: {e}"))
    }
    fn cell_now(&self, table: usize, row: u16, col: u16) -> Say<CellSpot> {
        let (_, host, ctrl, t) = self.grid(table)?;
        let covers = |c: &rhwp::model::table::Cell| (c.row..c.row + c.row_span.max(1)).contains(&row) && (c.col..c.col + c.col_span.max(1)).contains(&col);
        let index = t.cells.iter().position(covers).ok_or("칸을 찾지 못했습니다")?;
        let c = &t.cells[index];
        if (c.row, c.col) != (row, col) {
            return Err("다른 칸에 합쳐진 자리입니다. 합친 칸의 왼쪽 위 번호를 씁니다".into());
        }
        Ok(CellSpot { host, ctrl, row, col, index })
    }
    fn cell_model(&self, c: CellSpot) -> &rhwp::model::table::Cell {
        let Control::Table(t) = &self.para(c.host).controls[c.ctrl] else { unreachable!("a table") };
        &t.cells[c.index]
    }

    // ---------------------------------------------------------------- the end

    /// Nothing but the named places may differ from what it was.
    fn untouched(&self) -> Say<()> {
        let doc = self.core.document();
        for (sec, keys) in self.keys.iter().enumerate() {
            let paras = &doc.sections[sec].paragraphs;
            if keys.len() != paras.len() {
                return Err(format!("문단이 {}개여야 하는데 {}개입니다", keys.len(), paras.len()));
            }
            for (key, p) in keys.iter().zip(paras) {
                if let Some(was) = self.was.get(key)
                    && !self.touched.contains(key)
                    && *was != look::paragraph(doc, p)
                {
                    return Err(format!("부탁하지 않은 문단 p{key}이 달라졌습니다: 「{}」", short(&p.text)));
                }
            }
        }
        for (key, was) in &self.was_frames {
            // Something in a cell was changed: the table around it was not.
            if self.touched.contains(key)
                && !self.reframed.contains(key)
                && let Ok(s) = self.spot(*key)
                && *was != look::around_tables(doc, self.para(s))
            {
                return Err(format!("p{key}의 표에서 부탁하지 않은 것(폭, 자리, 여백, 캡션 따위)이 달라졌습니다"));
            }
        }
        for key in 1..=self.first {
            if !self.gone.contains(&key) && self.spot(key).is_err() {
                return Err(format!("부탁하지 않은 문단 p{key}이 사라졌습니다"));
            }
        }
        for ((table, r, c), was) in &self.was_cells {
            if self.touched_cells.contains(&(*table, *r, *c)) || self.grids[*table].is_none() {
                continue;
            }
            let (rows, cols) = (self.row(*table, *r), self.col(*table, *c));
            let (Ok(row), Ok(col)) = (rows, cols) else { continue }; // a row that was taken out
            let now = self.cell_now(*table, row, col).map(|s| look::cell(doc, self.cell_model(s)));
            if now.as_ref() != Ok(was) {
                return Err(format!("부탁하지 않은 칸 t{}r{r}c{c}이 달라졌습니다", table + 1));
            }
        }
        Ok(())
    }

    /// The finished file, read back and held against what is in memory.
    pub fn save(&mut self, kind: Kind) -> Say<Vec<u8>> {
        self.untouched()?;
        // Everything the engine derives from the document, once more from the start.
        let whole = self.core.document().clone();
        self.core.set_document(whole);
        self.untouched()?;
        self.new_preview();
        let bytes = match kind {
            Kind::Hwp => self.core.export_hwp_native(),
            Kind::Hwpx => self.core.export_hwpx_native(),
        }
        .map_err(|e| e.to_string())?;
        let bytes = if kind == Kind::Hwpx && !self.done.is_empty() { self.new_preview_parts(&bytes)? } else { bytes };
        let now = census::of(&bytes)?;
        if let Some(was) = &self.bytes {
            let (plain, lost) = Session::lost(was, kind, Some(self.core.document()))?;
            if !lost.is_empty() {
                return Err(lost);
            }
            let less = census::losses(&plain, &now);
            if let Some((k, a, b)) = less.first().filter(|_| !self.removes) {
                return Err(format!("부탁하지 않은 것이 줄었습니다: {} {a} → {b}", census::word(k)));
            }
        }
        let back = DocumentCore::from_bytes(&bytes).map_err(|e| format!("저장한 파일을 다시 열지 못했습니다: {e}"))?;
        same(self.core.document(), back.document())?;
        self.second_reader(&bytes)?;
        self.old_title(&bytes);
        Ok(bytes)
    }

    /// What this document would lose by being opened and saved, in words; empty = nothing. The engine
    /// leaves out what it does not know, before any step is done.
    pub fn loses(bytes: &[u8], kind: Kind) -> Say<String> {
        Session::lost(bytes, kind, None).map(|x| x.1)
    }
    fn lost(bytes: &[u8], kind: Kind, like: Option<&Document>) -> Say<(census::Census, String)> {
        let was = census::of(bytes)?;
        let plain = census::of(&Session::open(bytes)?.plain(kind, like)?).map_err(|e| format!("이 문서는 고쳐 저장하면 파일이 깨져 고치지 않습니다 ({e})"))?;
        let mut words: Vec<String> = Vec::new();
        for (k, a, b) in census::losses(&was, &plain) {
            let w = format!("{} {a} → {b}", census::word(&k));
            if words.len() < 5 {
                words.push(w);
            }
        }
        let say = if words.is_empty() { String::new() } else { format!("이 문서는 고쳐 저장하면 잃는 것이 있어 고치지 않습니다 ({})", words.join(", ")) };
        Ok((plain, say))
    }
    /// The little picture and the text that a file browser shows still say what was there before:
    /// words that were taken out must not live on in them.
    fn new_preview(&mut self) {
        if self.done.is_empty() {
            return;
        }
        let text = self.first_words();
        let Some(p) = &mut self.core.document_mut().preview else { return };
        p.text = p.text.as_ref().map(|_| text);
        // one white pixel
        if let Some(image) = &mut p.image {
            *image = rhwp::model::document::PreviewImage { format: rhwp::model::document::PreviewImageFormat::Gif, data: WHITE.to_vec() };
        }
    }
    /// In HWPX these are parts of the package that the engine only passes on.
    fn new_preview_parts(&self, bytes: &[u8]) -> Say<Vec<u8>> {
        let e = |e: geul_core::Error| e.to_string();
        let zip = geul_core::zip::Archive::open(bytes).map_err(e)?;
        let new: Vec<(String, Vec<u8>)> = zip
            .order()
            .into_iter()
            .filter(|n| n.starts_with("Preview/") && !n.ends_with('/'))
            .map(|n| (n.to_string(), if n.ends_with(".txt") { self.first_words().into_bytes() } else { WHITE_PNG.to_vec() }))
            .collect();
        if new.is_empty() { Ok(bytes.to_vec()) } else { zip.rewrite(&new).map_err(e) }
    }
    fn first_words(&self) -> String {
        let doc = self.core.document();
        let mut text = String::new();
        for p in doc.sections.iter().flat_map(|s| &s.paragraphs) {
            text += look::words(p);
            for t in tables(p) {
                t.cells.iter().for_each(|c| text += &format!("<{}>", look::cell_text(c)));
            }
            text += "\r\n";
            if text.chars().count() > 1000 {
                break;
            }
        }
        text.chars().take(1000).collect()
    }

    /// The title in the file's own description is often the first line, and stays when that is
    /// changed. It is the person's to change; that old words live on in it has to be said.
    fn old_title(&mut self, bytes: &[u8]) {
        let title = if bytes.starts_with(b"PK") {
            let zip = geul_core::zip::Archive::open(bytes).ok();
            let part = zip.as_ref().and_then(|z| z.read(z.find("Contents/content.hpf")?, &mut geul_core::inflate::Budget::default()).ok());
            let text = String::from_utf8(part.unwrap_or_default()).unwrap_or_default();
            let tree = roxmltree::Document::parse(&text).ok();
            let title = tree.as_ref().and_then(|t| t.descendants().find(|n| n.tag_name().name() == "title")).and_then(|n| n.text());
            title.unwrap_or_default().to_string()
        } else {
            // Property sets hold their words as UTF-16; numbers between them do not matter here.
            let file = geul_core::hwp::Container::open(bytes).ok();
            let part = file.as_ref().and_then(|f| f.get("/\u{5}HwpSummaryInformation")).unwrap_or_default();
            String::from_utf16_lossy(&geul_core::hwp::u16s(part))
        };
        let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let (title, now) = (bare(&title), look::texts(self.core.document()).concat());
        let gone = self.done.iter().filter_map(|d| d.from.as_deref()).flat_map(str::lines).map(bare);
        if let Some(w) = gone.into_iter().find(|w| w.chars().count() >= 3 && title.contains(w.as_str()) && !now.contains(w.as_str())) {
            self.notes.push(format!("바꾸거나 지운 글이 문서 정보(제목 따위)에는 남아 있습니다: 「{}」", short(&w)));
        }
    }

    /// The engine reading its own file may miss its own mistakes: geul's reader looks as well.
    fn second_reader(&self, bytes: &[u8]) -> Say<()> {
        let doc = geul_core::read(bytes).map_err(|e| format!("저장한 파일을 geul이 읽지 못했습니다: {e}"))?;
        let mut there: HashMap<String, i64> = HashMap::new();
        for p in &doc.paras {
            let t: String = p.text().chars().filter(|c| c.is_alphanumeric()).collect();
            *there.entry(t).or_default() += 1;
        }
        let known: HashSet<&String> = self.was_texts.iter().collect();
        for t in look::texts(self.core.document()) {
            let n = there.entry(t.clone()).or_default();
            *n -= 1;
            // Words that were in the document before may be read differently by the two; new ones not.
            if *n < 0 && !known.contains(&t) {
                return Err(format!("넣은 글이 저장한 파일에서 읽히지 않습니다: 「{}」", short(&t)));
            }
        }
        Ok(())
    }
}

/// Every paragraph of `a` as it is in `b`.
pub fn same(a: &Document, b: &Document) -> Say<()> {
    if a.sections.len() != b.sections.len() {
        return Err("저장한 파일의 구역 수가 다릅니다".into());
    }
    let mut n = 0;
    for (x, y) in a.sections.iter().zip(&b.sections) {
        if x.paragraphs.len() != y.paragraphs.len() {
            return Err(format!("저장하면 문단 수가 달라집니다 ({}개 → {}개)", x.paragraphs.len(), y.paragraphs.len()));
        }
        for (p, q) in x.paragraphs.iter().zip(&y.paragraphs) {
            n += 1;
            let (l, r) = (look::paragraph(a, p), look::paragraph(b, q));
            if l != r {
                let at = l.chars().zip(r.chars()).take_while(|(l, r)| l == r).count();
                let part = |s: &str| s.chars().skip(at.saturating_sub(20)).take(60).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
                return Err(format!("저장하면 {n}번째 문단 「{}」이 달라집니다: 「{}」 → 「{}」", short(&p.text), part(&l), part(&r)));
            }
        }
    }
    Ok(())
}

fn base_of(p: &Paragraph) -> Base {
    Base { para: p.para_shape_id, style: p.style_id, letters: look::shape_at(p, 0) }
}
pub(crate) fn tables(p: &Paragraph) -> impl Iterator<Item = &Table> {
    p.controls.iter().filter_map(|c| if let Control::Table(t) = c { Some(&**t) } else { None })
}
pub(crate) fn short(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 40 { s.chars().take(40).collect::<String>() + "…" } else { s }
}

const WHITE_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\0\0\0\0:~\x9bU\0\0\0\nIDATx\x9cc\xf8\x0f\0\x01\x01\x01\0\xb18\xf6\x14\0\0\0\0IEND\xaeB`\x82";
const WHITE: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\xff\xff\xff\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";


// ---------------------------------------------------------------- reading

/// The document with the numbers that changes are asked for by, a line each.
pub fn outline(doc: &Document) -> Vec<String> {
    let (mut out, mut p_no, mut t_no) = (Vec::new(), 0, 0);
    for (sec, section) in doc.sections.iter().enumerate() {
        if sec > 0 {
            out.push(format!("── 구역 {} ──", sec + 1));
        }
        for p in &section.paragraphs {
            p_no += 1;
            let objects: Vec<String> = p
                .controls
                .iter()
                .filter(|c| !matches!(c, Control::Table(_) | Control::SectionDef(_) | Control::ColumnDef(_)))
                .map(|c| match c {
                    Control::Picture(x) => format!("[그림 {:.0}×{:.0}mm]", mm(x.common.width), mm(x.common.height)),
                    Control::Equation(e) => format!("[수식 {}]", short(&e.script)),
                    other => format!("[{}]", look::kind(other)),
                })
                .collect();
            let text = look::words(p);
            let mut line = format!("p{p_no}");
            if !objects.is_empty() {
                line += &format!(" {}", objects.join(""));
            }
            if !text.trim().is_empty() {
                line += &format!(" | {}", text.replace('\n', "⏎"));
            } else if tables(p).next().is_none() && objects.is_empty() {
                line += " (빈 문단)";
            }
            if !text.trim().is_empty() || tables(p).next().is_none() {
                line += &format!("  ⟨{}⟩", look::style(doc, p));
            }
            out.push(line);
            for t in tables(p) {
                t_no += 1;
                // The look that most cells have is said once, others where they are.
                let looks: Vec<String> = t.cells.iter().map(|c| look::cell_style(doc, c)).collect();
                let most = looks.iter().max_by_key(|l| looks.iter().filter(|x| x == l).count()).cloned().unwrap_or_default();
                out.push(format!("  t{t_no} 표 {}줄 {}칸  ⟨{most}⟩", t.row_count, t.col_count));
                for r in 0..t.row_count {
                    let cells: Vec<String> = t.cells.iter().zip(&looks).filter(|(c, _)| c.row == r).map(|(c, l)| cell_line(c, if *l == most { "" } else { l })).collect();
                    out.push(format!("    r{}: {}", r + 1, cells.join(" | ")));
                }
            }
        }
    }
    out
}
fn cell_line(c: &rhwp::model::table::Cell, look: &str) -> String {
    let mut at = format!("c{}", c.col + 1);
    if c.row_span > 1 || c.col_span > 1 {
        at += &format!("(합침, r{}c{}까지)", c.row + c.row_span, c.col + c.col_span);
    }
    let inner: Vec<&str> = c.paragraphs.iter().flat_map(|p| &p.controls).map(look::kind).collect();
    let inner = if inner.is_empty() { String::new() } else { format!(" [안에 {}]", inner.join(", ")) };
    let look = if look.is_empty() { String::new() } else { format!(" ⟨{look}⟩") };
    format!("{at}{inner} {}{look}", look::cell_text(c).replace('\n', "⏎"))
}
pub(crate) fn mm(hu: u32) -> f64 {
    hu as f64 * 25.4 / 7200.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let mut s = Session::blank().unwrap();
        let ops: Vec<Op> = serde_json::from_str(r#"[{"do":"insert","text":"하나\n둘\n셋"},{"do":"table","rows":[["가","나"],["다","라"]]}]"#).unwrap();
        s.run(&ops, &|_| Err(String::new())).unwrap();
        let bytes = s.save(Kind::Hwp).unwrap();
        Session::open(&bytes).unwrap()
    }

    /// If the engine did more than it was told, or a file loses something, nothing is saved.
    #[test]
    fn damage_that_nobody_asked_for_is_seen() {
        type Spoil = fn(&mut Session);
        let all: [(&str, Spoil); 7] = [
            ("p2", |s| s.core.document_mut().sections[0].paragraphs[1].text.replace_range(..3, "뭐")),
            ("문단이", |s| drop(s.core.document_mut().sections[0].paragraphs.remove(1))),
            ("p3", |s| {
                let p = &mut s.core.document_mut().sections[0].paragraphs;
                p[2].para_shape_id = p[2].para_shape_id.wrapping_add(1);
            }),
            ("p2", |s| {
                let doc = s.core.document_mut();
                let mut shape = doc.doc_info.char_shapes[0].clone();
                shape.bold = !shape.bold;
                doc.doc_info.char_shapes.push(shape);
                let id = doc.doc_info.char_shapes.len() as u32 - 1;
                doc.sections[0].paragraphs[1].char_shapes[0].char_shape_id = id;
            }),
            ("p4", |s| {
                let Control::Table(t) = &mut s.core.document_mut().sections[0].paragraphs[3].controls[0] else { panic!() };
                t.cells[2].paragraphs[0].text.clear();
            }),
            ("p4", |s| s.core.document_mut().sections[0].paragraphs[3].controls.clear()),
            ("t1r2c1", |s| {
                // the table was allowed to change, but not this cell
                let ops: Vec<Op> = serde_json::from_str(r#"[{"do":"set_text","at":"t1r1c1","text":"새"}]"#).unwrap();
                s.run(&ops, &|_| Err(String::new())).unwrap();
                let Control::Table(t) = &mut s.core.document_mut().sections[0].paragraphs[3].controls[0] else { panic!() };
                t.cells[2].border_fill_id = 0;
            }),
        ];
        assert!(session().save(Kind::Hwp).is_ok());
        for (words, spoil) in all {
            let mut s = session();
            spoil(&mut s);
            let e = s.save(Kind::Hwp).expect_err(words);
            assert!(e.contains(words), "{words}: {e}");
        }
    }
}
