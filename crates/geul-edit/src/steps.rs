//! One step after the other. Each looks at the document again before it says that it is done.
use crate::look::{self, char_shape, para_shape};
use crate::ops::{Align, Look, Many, Op};
use crate::*;
use rhwp::model::style::{Alignment, UnderlineType};
use serde_json::{Value, json};

/// A picture as it is on disk.
pub struct Image {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
}

impl Image {
    /// PNG and JPEG say their size near the beginning.
    pub fn read(bytes: Vec<u8>) -> Say<Image> {
        let be = |i: usize, n: usize| bytes.get(i..i + n).map(|b| b.iter().fold(0u32, |a, &x| a << 8 | x as u32));
        let whole = if bytes.starts_with(b"\x89PNG") { bytes.windows(4).rev().take(64).any(|w| w == b"IEND") } else { bytes.windows(2).rev().take(4096).any(|w| w == [0xff, 0xd9]) };
        if bytes.starts_with(&[0x89]) && !whole || bytes.starts_with(&[0xff, 0xd8]) && !whole {
            return Err("그림 파일이 끝까지 있지 않습니다".into());
        }
        let found = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            be(16, 4).zip(be(20, 4)).map(|(w, h)| ("png", w, h))
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            let mut i = 2;
            loop {
                match (be(i, 1), be(i + 1, 1)) {
                    (Some(0xff), Some(0xff)) => i += 1,
                    (Some(0xff), Some(m)) if (0xc0..=0xcf).contains(&m) && ![0xc4, 0xc8, 0xcc].contains(&m) => {
                        break be(i + 7, 2).zip(be(i + 5, 2)).map(|(w, h)| ("jpg", w, h));
                    }
                    (Some(0xff), Some(m)) if m != 0xd9 && m != 0xda => i += 2 + be(i + 2, 2).unwrap_or(2).max(2) as usize,
                    _ => break None,
                }
            }
        } else {
            return Err("PNG와 JPG 그림만 넣습니다".into());
        };
        match found {
            Some((ext, w, h)) if w > 0 && h > 0 && w <= 30_000 && h <= 30_000 => Ok(Image { bytes, ext, width: w, height: h }),
            _ => Err("그림의 크기를 읽지 못했습니다".into()),
        }
    }
}

/// `표가`, `그림이`
fn is(words: &str) -> String {
    let last = words.chars().last().unwrap_or(' ') as u32;
    let closed = (0xac00..=0xd7a3).contains(&last) && (last - 0xac00) % 28 != 0;
    format!("{words}{}", if closed { "이" } else { "가" })
}
fn e(e: impl std::fmt::Display) -> String {
    e.to_string()
}
/// Letters a document cannot hold, and line breaks where one line is asked for.
fn clean(text: &str) -> Say<String> {
    let text = text.replace("\r\n", "\n");
    match text.chars().find(|c| c.is_control() && !matches!(c, '\n' | '\t') || matches!(c, '\u{fffe}' | '\u{ffff}')) {
        Some(c) => Err(format!("넣을 수 없는 글자가 있습니다 (U+{:04X})", c as u32)),
        None => Ok(text),
    }
}
fn len(p: &Paragraph) -> usize {
    p.text.chars().count()
}
/// Things that go with a paragraph when it is deleted: also a change of columns or of the page.
fn goes_along(p: &Paragraph) -> Vec<&'static str> {
    let mut all = objects(p);
    if p.controls.iter().any(|c| matches!(c, Control::ColumnDef(_))) {
        all.push("단 설정");
    }
    all
}
/// Things in a paragraph that a person would miss.
fn objects(p: &Paragraph) -> Vec<&'static str> {
    p.controls.iter().filter(|c| !matches!(c, Control::SectionDef(_) | Control::ColumnDef(_))).map(look::kind).collect()
}
fn holds_the_page(p: &Paragraph) -> bool {
    p.controls.iter().any(|c| matches!(c, Control::SectionDef(_)))
}
fn hash_color(s: &str) -> Say<String> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) { Ok(format!("#{}", hex.to_lowercase())) } else { Err(format!("색은 #1f3864처럼 적습니다: 「{s}」")) }
}

impl Session {
    /// Works off all steps, or stops at the first that cannot be done.
    pub fn run(&mut self, all: &[Op], picture: &dyn Fn(&str) -> Say<Image>) -> Say<()> {
        for (i, op) in all.iter().enumerate() {
            let (what, from, to) = self.step(op, picture).map_err(|why| format!("{}번째 일: {why}", i + 1))?;
            self.fresh = false;
            self.removes |= Self::takes_away(op);
            self.done.push(Done { n: i + 1, what, from, to });
        }
        Ok(())
    }

    /// The steps after which a file may hold less than before.
    fn takes_away(op: &Op) -> bool {
        !matches!(op, Op::Insert { .. } | Op::Move { .. } | Op::Look { .. } | Op::NewPage { .. } | Op::Table { .. } | Op::InsertRows { .. } | Op::InsertCols { .. } | Op::ColWidths { .. } | Op::Picture { .. })
    }

    fn step(&mut self, op: &Op, picture: &dyn Fn(&str) -> Say<Image>) -> Say<(String, Option<String>, Option<String>)> {
        let some = |s: String| Some(s);
        Ok(match op {
            Op::Insert { after, before, text, look, like, name } => {
                let text = clean(text)?;
                let like = like.as_ref().map(|l| self.one_para(l)).transpose()?;
                let mut first = None;
                let mut anchor: Option<u32> = None;
                for line in text.split('\n') {
                    let key = match anchor {
                        None => self.room(after, before, like)?,
                        Some(k) => self.new_after(k, like.or(first))?,
                    };
                    self.write(key, line)?;
                    if let Some(l) = look {
                        self.look_at(key, l, None)?;
                    }
                    first.get_or_insert(key);
                    anchor = Some(key);
                }
                self.name(name, Place::Para(first.expect("a text has a line")))?;
                (format!("문단 {}개 넣음", text.split('\n').count()), None, some(text))
            }
            Op::SetText { at, text, look } => {
                let text = clean(text)?;
                match self.place(at)? {
                    Place::Para(key) => {
                        let was = self.para(self.spot(key)?).text.clone();
                        let mut lines = text.split('\n');
                        self.write(key, lines.next().unwrap_or_default())?;
                        let mut keys = vec![key];
                        for line in lines {
                            let k = self.new_after(*keys.last().expect("one"), Some(key))?;
                            self.write(k, line)?;
                            keys.push(k);
                        }
                        for k in keys.iter().filter(|_| look.is_some()) {
                            self.look_at(*k, look.as_ref().expect("some"), None)?;
                        }
                        (format!("{at} 글 바꿈"), some(was), some(text))
                    }
                    Place::Cell(t, r, c) => {
                        let was = look::cell_text(self.cell_model(self.cell(t, r, c)?));
                        self.write_cell(t, r, c, &text)?;
                        if let Some(l) = look {
                            self.look_at_cell(t, r, c, l, None)?;
                        }
                        (format!("{at} 칸 글 바꿈"), some(was), some(text))
                    }
                    Place::Table(_) => return Err("표에는 칸 번호까지 적습니다 (t1r2c3)".into()),
                }
            }
            Op::Replace { find, with, at, times } => {
                let n = self.replace(find, with, at.as_deref())?;
                if n == 0 {
                    let away = if at.is_none() { self.elsewhere(find) } else { 0 };
                    let where_ = if away > 0 { format!(". 아직 바꾸지 못하는 곳(머리말, 각주, 글상자, 캡션, 표 안의 표)에 {away}번 있습니다") } else { String::new() };
                    return Err(format!("「{}」을 찾지 못했습니다{where_}", short(find)));
                }
                if let Some(t) = times.filter(|t| *t != n) {
                    return Err(format!("「{}」이 {t}번 나와야 하는데 {n}번 나옵니다", short(find)));
                }
                (format!("찾아 바꿈 {n}곳"), some(find.clone()), some(with.clone()))
            }
            Op::Delete { at, to, with_objects } => {
                let keys = self.stretch(at, to.as_deref())?;
                let mut was = Vec::new();
                for k in &keys {
                    let p = self.para(self.spot(*k)?);
                    let things = if holds_the_page(p) { vec![] } else { goes_along(p) };
                    if !things.is_empty() && !with_objects {
                        return Err(format!("p{k}에는 {} 들어 있어 함께 지워집니다. 그래도 지우려면 with_objects를 true로 적습니다", is(&things.join(", "))));
                    }
                    if p.column_type != rhwp::model::paragraph::ColumnBreakType::None {
                        self.notes.push(format!("p{k}에 걸린 쪽이나 단 나눔도 함께 지웠습니다"));
                    }
                    was.push(self.para(self.spot(*k)?).text.clone());
                    self.remove(*k)?;
                }
                (format!("문단 {}개 지움", keys.len()), some(was.join("\n")), None)
            }
            Op::Move { at, to, after, before } => {
                let keys = self.stretch(at, to.as_deref())?;
                let (anchor, behind) = self.anchor(after, before)?.ok_or("어디로 옮길지 after나 before로 적습니다")?;
                if keys.contains(&anchor) {
                    return Err("옮기는 문단 자신의 옆으로는 옮길 수 없습니다".into());
                }
                self.carry(&keys, anchor, behind)?;
                (format!("문단 {}개 옮김", keys.len()), None, None)
            }
            Op::Look { at, look, text } => {
                let places = match at {
                    Many::One(a) => vec![a.clone()],
                    Many::All(a) => a.clone(),
                };
                if places.is_empty() || !(look.letters() || look.paragraph() || look.fill.is_some()) {
                    return Err("바꿀 자리와 모양을 적습니다".into());
                }
                for a in &places {
                    match self.place(a)? {
                        Place::Para(k) => self.look_at(k, look, text.as_deref())?,
                        Place::Cell(t, r, c) => self.look_at_cell(t, r, c, look, text.as_deref())?,
                        Place::Table(t) => {
                            let cells: Vec<(u16, u16)> = self.grid(t)?.3.cells.iter().map(|c| (c.row, c.col)).collect();
                            for (row, col) in cells {
                                let s = self.cell_now(t, row, col)?;
                                self.touch_now(t, row, col);
                                self.cell_look(t, s, look, text.as_deref())?;
                            }
                        }
                    }
                }
                (format!("{} 모양 바꿈", places.join(", ")), None, None)
            }
            Op::NewPage { before } => {
                let key = self.one_para(before)?;
                let s = self.spot(key)?;
                if s.para == 0 {
                    return Err("구역의 첫 문단은 이미 새 쪽에서 시작합니다".into());
                }
                self.touched.insert(key);
                self.reframed.insert(key);
                self.core.mark_page_break_at_paragraph_start_native(s.sec, s.para).map_err(e)?;
                if self.para(s).column_type != rhwp::model::paragraph::ColumnBreakType::Page {
                    return Err("쪽 나눔이 들어가지 않았습니다".into());
                }
                (format!("{before} 앞에서 쪽 나눔"), None, None)
            }
            Op::Table { after, before, rows, widths, header, look, name } => {
                let number = self.table(after, before, rows, widths.as_deref(), *header)?;
                if let Some(l) = look {
                    self.step(&Op::Look { at: Many::One(format!("t{}", number + 1)), look: l.clone(), text: None }, picture)?;
                }
                self.name(name, Place::Table(number))?;
                (format!("표 {}줄 {}칸 넣음 (t{})", rows.len(), rows[0].len(), number + 1), None, some(rows.iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n")))
            }
            Op::InsertRows { at, after, before, rows, look } => {
                self.grow(at, *after, *before, rows, look.as_ref(), true)?;
                (format!("{at}에 줄 {}개 넣음", rows.len()), None, some(rows.iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n")))
            }
            Op::ColWidths { at, widths } => {
                let Place::Table(t) = self.place(at)? else { return Err("표 번호를 적습니다 (t1)".into()) };
                let total = self.grid(t)?.3.common.width;
                self.widths(t, widths, total)?;
                (format!("{at} 칸 폭 바꿈"), None, None)
            }
            Op::InsertCols { at, after, before, cols, look } => {
                self.grow(at, *after, *before, cols, look.as_ref(), false)?;
                (format!("{at}에 칸 {}개 넣음", cols.len()), None, some(cols.iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n")))
            }
            Op::DeleteRows { at, from, to, with_objects } => {
                let was = self.shrink(at, *from, to.unwrap_or(*from), true, *with_objects)?;
                (format!("{at}의 줄 {from}~{} 지움", to.unwrap_or(*from)), some(was), None)
            }
            Op::DeleteCols { at, from, to, with_objects } => {
                let was = self.shrink(at, *from, to.unwrap_or(*from), false, *with_objects)?;
                (format!("{at}의 칸 {from}~{} 지움", to.unwrap_or(*from)), some(was), None)
            }
            Op::DeleteTable { at, with_objects } => {
                let Place::Table(t) = self.place(at)? else { return Err("표 번호를 적습니다 (t1)".into()) };
                let (grid, host, ctrl, model) = self.grid(t)?;
                let (key, nth) = (grid.host, grid.nth);
                let was = model.cells.iter().map(look::cell_text).collect::<Vec<_>>().join(" | ");
                let things: Vec<&str> = model.cells.iter().flat_map(|c| &c.paragraphs).flat_map(objects).collect();
                if !things.is_empty() && !with_objects {
                    return Err(format!("{at}의 칸에는 {} 들어 있어 함께 지워집니다. 그래도 지우려면 with_objects를 true로 적습니다", is(&things.join(", "))));
                }
                let before = self.para(host).controls.len();
                self.touched.insert(key);
                self.reframed.insert(key);
                self.core.delete_table_control_native(host.sec, host.para, ctrl).map_err(e)?;
                if self.para(host).controls.len() + 1 != before {
                    return Err("표가 지워지지 않았습니다".into());
                }
                self.grids[t] = None;
                for g in self.grids.iter_mut().flatten().filter(|g| g.host == key && g.nth > nth) {
                    g.nth -= 1;
                }
                // The empty line that only carried the table goes with it.
                let p = self.para(host);
                if p.text.trim().is_empty() && p.controls.is_empty() && self.keys[host.sec].len() > 1 {
                    self.remove(key)?;
                }
                (format!("{at} 지움"), some(was), None)
            }
            Op::Merge { from, to, text } => {
                let (Place::Cell(t, r, c), Place::Cell(t2, r2, c2)) = (self.place(from)?, self.place(to)?) else { return Err("칸 번호를 적습니다 (t1r2c1)".into()) };
                if t != t2 {
                    return Err("한 표 안의 칸만 합칩니다".into());
                }
                let (a, b) = (self.cell(t, r, c)?, self.cell(t, r2, c2)?);
                if b.row < a.row || b.col < a.col || (a.row, a.col) == (b.row, b.col) {
                    return Err("왼쪽 위 칸에서 오른쪽 아래 칸까지 적습니다".into());
                }
                let was: Vec<String> = self.grid(t)?.3.cells.iter().filter(|x| (a.row..=b.row).contains(&x.row) && (a.col..=b.col).contains(&x.col)).map(look::cell_text).filter(|x| !x.trim().is_empty()).collect();
                self.touch_block(t, (a.row, a.col), (b.row, b.col));
                let wide = self.grid(t)?.3.common.width;
                self.core.merge_table_cells_native(a.host.sec, a.host.para, a.ctrl, a.row, a.col, b.row, b.col).map_err(|why| if why.to_string().contains("병합 범위") { "이미 합친 칸이 범위에 걸쳐 있습니다. 그 칸까지 모두 들어가게 적습니다".into() } else { e(why) })?;
                self.set_width(t, wide)?;
                let m = self.cell_model(self.cell_now(t, a.row, a.col)?);
                if m.row + m.row_span <= b.row || m.col + m.col_span <= b.col {
                    return Err("칸이 합쳐지지 않았습니다".into());
                }
                match text {
                    Some(x) => self.write_cell(t, r, c, &clean(x)?)?,
                    None => {
                        let now: String = look::cell_text(m).split_whitespace().collect();
                        let all: String = was.concat().split_whitespace().collect();
                        if now != all {
                            return Err("합치면서 칸의 글이 달라졌습니다".into());
                        }
                        if was.len() > 1 {
                            self.notes.push(format!("{from}: 합친 칸에 글 {}개가 이어져 있습니다. 하나만 두려면 merge에 text를 적습니다", was.len()));
                        }
                    }
                }
                (format!("{from}부터 {to}까지 합침"), some(was.join(" | ")), text.clone())
            }
            Op::Split { at, rows, cols } => {
                let Place::Cell(t, r, c) = self.place(at)? else { return Err("칸 번호를 적습니다 (t1r2c1)".into()) };
                self.split(t, r, c, *rows, *cols)?;
                (format!("{at} 나눔"), None, None)
            }
            Op::Picture { after, before, file, width_mm, align, alt, name } => {
                let image = picture(file)?;
                let key = self.picture(after, before, &image, *width_mm, align.unwrap_or(Align::Center), alt)?;
                self.name(name, Place::Para(key))?;
                (format!("그림 넣음 ({}×{})", image.width, image.height), None, some(file.clone()))
            }
        })
    }

    // ---------------------------------------------------------------- paragraphs

    fn name(&mut self, name: &Option<String>, place: Place) -> Say<()> {
        let Some(n) = name else { return Ok(()) };
        let numbered = |c: char| n.strip_prefix(c).is_some_and(|x| x.starts_with(|d: char| d.is_ascii_digit()));
        if n.trim().is_empty() || n.contains('.') || numbered('p') || numbered('t') {
            return Err(format!("「{n}」은 이름으로 쓸 수 없습니다 (번호처럼 보이거나 점이 들어 있음)"));
        }
        if self.names.insert(n.clone(), place).is_some() {
            return Err(format!("「{n}」이라는 이름을 두 번 붙였습니다"));
        }
        Ok(())
    }
    fn one_para(&self, word: &str) -> Say<u32> {
        match self.place(word)? {
            Place::Para(k) => Ok(k),
            Place::Table(t) => Ok(self.grid(t)?.0.host),
            Place::Cell(..) => Err(format!("「{word}」: 여기에는 문단 번호를 적습니다")),
        }
    }
    fn anchor(&self, after: &Option<String>, before: &Option<String>) -> Say<Option<(u32, bool)>> {
        match (after, before) {
            (Some(_), Some(_)) => Err("after와 before 가운데 하나만 적습니다".into()),
            (Some(a), None) => Ok(Some((self.one_para(a)?, true))),
            (None, Some(b)) => Ok(Some((self.one_para(b)?, false))),
            (None, None) => Ok(None),
        }
    }
    /// From one paragraph to another, as they stand now.
    fn stretch(&self, at: &str, to: Option<&str>) -> Say<Vec<u32>> {
        if to.is_none() && matches!(self.place(at)?, Place::Table(_)) {
            return Err("표는 delete_table로 지웁니다. 옮기려면 표가 든 문단 번호를 적습니다".into());
        }
        let a = self.spot(self.one_para(at)?)?;
        let b = to.map(|t| self.spot(self.one_para(t)?)).transpose()?.unwrap_or(a);
        if a.sec != b.sec || b.para < a.para {
            return Err("앞 문단에서 뒤 문단까지, 한 구역 안에서 적습니다".into());
        }
        Ok(self.keys[a.sec][a.para..=b.para].to_vec())
    }
    /// An empty paragraph where the new thing goes; at the end if nothing is said.
    fn room(&mut self, after: &Option<String>, before: &Option<String>, like: Option<u32>) -> Say<u32> {
        match self.anchor(after, before)? {
            Some((k, true)) => self.new_after(k, like),
            Some((k, false)) => {
                let s = self.spot(k)?;
                if holds_the_page(self.para(s)) {
                    // The first paragraph carries the page setup and must stay the first.
                    return Err("구역의 첫 문단 앞에는 넣지 못합니다. 첫 문단의 글을 set_text로 바꾸고 원래 글을 뒤에 넣습니다".into());
                }
                self.new_at(s.sec, s.para, like.unwrap_or(k))
            }
            None if self.fresh => Ok(self.keys[0][0]),
            None => {
                let k = *self.keys.last().and_then(|s| s.last()).ok_or("빈 문서입니다")?;
                let left = self.tail.take() == Some(k);
                let p = self.para(self.spot(k)?);
                if left && p.text.is_empty() && p.controls.is_empty() && like.is_none() {
                    return Ok(k);
                }
                self.new_after(k, like)
            }
        }
    }
    /// For a table or a picture: a line that looks like most of the text, and has no number of its
    /// own. Beside a numbered heading it would count along, and so would every cell.
    fn plain_room(&mut self, after: &Option<String>, before: &Option<String>) -> Say<u32> {
        let key = self.room(after, before, None)?;
        let s = self.spot(key)?;
        let base = self.usual.clone();
        let p = &mut self.core.document_mut().sections[s.sec].paragraphs[s.para];
        p.para_shape_id = base.para;
        p.style_id = base.style;
        p.char_shapes = vec![rhwp::model::paragraph::CharShapeRef { start_pos: 0, char_shape_id: base.letters }];
        self.base.insert(key, base);
        self.touched.insert(key);
        let flat = r#"{"headType":"None","indent":0,"marginLeft":0,"marginRight":0,"spacingBefore":0,"spacingAfter":0}"#;
        self.core.apply_para_format_native(s.sec, s.para, flat).map_err(e)?;
        Ok(key)
    }
    fn new_after(&mut self, key: u32, like: Option<u32>) -> Say<u32> {
        let s = self.spot(key)?;
        self.new_at(s.sec, s.para + 1, like.unwrap_or(key))
    }
    fn new_at(&mut self, sec: usize, at: usize, like: u32) -> Say<u32> {
        let base = self.base.get(&like).cloned().ok_or("모양을 따를 문단이 없습니다")?;
        self.core.insert_paragraph_native(sec, at).map_err(e)?;
        let key = self.next;
        self.next += 1;
        self.keys[sec].insert(at, key);
        let p = &mut self.core.document_mut().sections[sec].paragraphs[at];
        p.para_shape_id = base.para;
        p.style_id = base.style;
        p.char_shapes = vec![rhwp::model::paragraph::CharShapeRef { start_pos: 0, char_shape_id: base.letters }];
        self.base.insert(key, base);
        self.in_step()?;
        Ok(key)
    }
    fn in_step(&self) -> Say<()> {
        let doc = self.core.document();
        let ok = self.keys.iter().zip(&doc.sections).all(|(k, s)| k.len() == s.paragraphs.len());
        ok.then_some(()).ok_or_else(|| "문단 수가 예상과 다릅니다".into())
    }
    fn remove(&mut self, key: u32) -> Say<()> {
        let s = self.spot(key)?;
        let p = self.para(s);
        if holds_the_page(p) {
            return Err(format!("p{key}은 구역의 첫 문단이라 지우지 못합니다. 글만 비우려면 set_text에 빈 글을 적습니다"));
        }
        if !p.orphan_field_ends.is_empty() || p.controls.iter().filter(|c| matches!(c, Control::Field(_))).count() != p.field_ranges.len() {
            return Err(format!("p{key}에는 다른 문단과 이어진 필드가 있어 지우지 못합니다"));
        }
        self.core.delete_paragraph_native(s.sec, s.para).map_err(e)?;
        self.keys[s.sec].remove(s.para);
        self.gone.insert(key);
        for g in self.grids.iter_mut().filter(|g| g.as_ref().is_some_and(|g| g.host == key)) {
            *g = None;
        }
        self.in_step()
    }
    fn carry(&mut self, keys: &[u32], anchor: u32, behind: bool) -> Say<()> {
        let to = self.spot(anchor)?;
        if !behind && holds_the_page(self.para(to)) {
            return Err("구역의 첫 문단 앞으로는 옮기지 못합니다".into());
        }
        let mut last = anchor;
        for (i, &key) in keys.iter().enumerate() {
            let from = self.spot(key)?;
            let p = self.para(from);
            if holds_the_page(p) {
                return Err(format!("p{key}은 구역의 첫 문단이라 옮기지 못합니다"));
            }
            if goes_along(p).contains(&"단 설정") {
                return Err(format!("p{key}에는 단 설정이 들어 있어 옮기면 다른 글의 단까지 바뀝니다. 옮기지 않습니다"));
            }
            if !p.orphan_field_ends.is_empty() || p.controls.iter().filter(|c| matches!(c, Control::Field(_))).count() != p.field_ranges.len() {
                return Err(format!("p{key}에는 다른 문단과 이어진 필드가 있어 옮기지 못합니다"));
            }
            let whole = p.clone();
            let was = look::paragraph(self.core.document(), &whole);
            let a = self.spot(last)?;
            let at = if i > 0 || behind { a.para + 1 } else { a.para };
            self.core.insert_paragraph_native(a.sec, at).map_err(e)?;
            self.keys[a.sec].insert(at, 0);
            self.core.document_mut().sections[a.sec].paragraphs[at] = whole;
            let old = self.keys[from.sec].iter().position(|k| *k == key).expect("still there");
            self.core.delete_paragraph_native(from.sec, old).map_err(e)?;
            self.keys[from.sec].remove(old);
            let new = self.keys[a.sec].iter().position(|k| *k == 0).expect("just put there");
            self.keys[a.sec][new] = key;
            self.in_step()?;
            // Lines below it must know how high it is.
            let whole = self.core.document().clone();
            self.core.set_document(whole);
            let shape = self.para(Spot { sec: a.sec, para: new }).para_shape_id;
            self.core.set_para_shape_id_native(a.sec, new, shape).map_err(e)?;
            if look::paragraph(self.core.document(), self.para(self.spot(key)?)) != was {
                return Err(format!("p{key}이 옮기면서 달라졌습니다"));
            }
            last = key;
        }
        Ok(())
    }

    /// The whole text of one paragraph.
    fn write(&mut self, key: u32, line: &str) -> Say<()> {
        let s = self.spot(key)?;
        let p = self.para(s);
        let things = objects(p);
        if !things.is_empty() {
            return Err(format!("p{key}에는 {} 들어 있어 글을 통째로 바꾸지 않습니다. 바꿀 낱말만 replace로 적습니다", is(&things.join(", "))));
        }
        let n = len(p);
        self.touched.insert(key);
        if n > 0 {
            // New words take the look of the first letter: put them behind it, then take the old ones out.
            self.core.insert_text_native(s.sec, s.para, 1, line).map_err(e)?;
            let put = line.chars().count();
            if n > 1 {
                self.core.delete_text_native(s.sec, s.para, 1 + put, n - 1).map_err(e)?;
            }
            self.core.delete_text_native(s.sec, s.para, 0, 1).map_err(e)?;
        } else if !line.is_empty() {
            self.core.insert_text_native(s.sec, s.para, 0, line).map_err(e)?;
        }
        let now = &self.para(s).text;
        if now != line {
            return Err(format!("p{key}의 글이 「{}」이어야 하는데 「{}」입니다", short(line), short(now)));
        }
        Ok(())
    }

    fn replace(&mut self, find: &str, with: &str, at: Option<&str>) -> Say<usize> {
        let (find, with) = (clean(find)?, clean(with)?);
        if find.is_empty() || find.contains('\n') || with.contains('\n') {
            return Err("한 줄 안의 글만 찾아 바꿉니다. 문단을 나누려면 set_text나 insert를 씁니다".into());
        }
        let place = at.map(|a| self.place(a)).transpose()?;
        let mut count = 0;
        let keys: Vec<u32> = match &place {
            None => self.keys.concat(),
            Some(Place::Para(k)) => vec![*k],
            _ => vec![],
        };
        for key in keys {
            let s = self.spot(key)?;
            let hits = matches(&self.para(s).text, &find);
            if hits.is_empty() {
                continue;
            }
            self.touched.insert(key);
            self.reframed.insert(key);
            let (want, things) = (self.para(s).text.replace(&find, &with), self.para(s).controls.len());
            for at in hits.iter().rev() {
                self.core.insert_text_native(s.sec, s.para, at + 1, &with).map_err(e)?;
                self.core.delete_text_native(s.sec, s.para, at + 1 + with.chars().count(), find.chars().count() - 1).map_err(e)?;
                self.core.delete_text_native(s.sec, s.para, *at, 1).map_err(e)?;
            }
            let p = self.para(s);
            if p.text != want || p.controls.len() != things {
                return Err(format!("p{key}에서 바꾼 결과가 예상과 다릅니다: 「{}」", short(&p.text)));
            }
            count += hits.len();
        }
        let tables: Vec<usize> = match &place {
            None => (0..self.grids.len()).filter(|t| self.grids[*t].is_some()).collect(),
            Some(Place::Table(t)) | Some(Place::Cell(t, ..)) => vec![*t],
            _ => vec![],
        };
        for t in tables {
            let only = if let Some(Place::Cell(_, r, c)) = &place { Some(self.cell(t, *r, *c)?) } else { None };
            let (_, host, ctrl, model) = self.grid(t)?;
            let mut todo = Vec::new();
            for (ci, c) in model.cells.iter().enumerate().filter(|(ci, _)| only.is_none_or(|o| o.index == *ci)) {
                for (pi, p) in c.paragraphs.iter().enumerate() {
                    let hits = matches(&p.text, &find);
                    if !hits.is_empty() {
                        todo.push((c.row, c.col, ci, pi, hits, p.text.replace(&find, &with)));
                    }
                }
            }
            for (row, col, ci, pi, hits, want) in todo {
                self.touch_now(t, row, col);
                for at in hits.iter().rev() {
                    self.core.insert_text_in_cell_native(host.sec, host.para, ctrl, ci, pi, at + 1, &with).map_err(e)?;
                    self.core.delete_text_in_cell_native(host.sec, host.para, ctrl, ci, pi, at + 1 + with.chars().count(), find.chars().count() - 1).map_err(e)?;
                    self.core.delete_text_in_cell_native(host.sec, host.para, ctrl, ci, pi, *at, 1).map_err(e)?;
                }
                if self.grid(t)?.3.cells[ci].paragraphs[pi].text != want {
                    return Err(format!("t{}의 칸에서 바꾼 결과가 예상과 다릅니다", t + 1));
                }
                count += hits.len();
            }
        }
        if place.is_none() && !with.contains(&find) {
            let left = self.elsewhere(&find);
            if left > 0 {
                self.notes.push(format!("「{}」이 표 안의 표, 글상자, 머리말, 각주, 캡션 같은 곳에 {left}번 남아 있습니다. 그곳은 아직 바꾸지 못합니다", short(&find)));
            }
        }
        Ok(count)
    }
    /// How often the words stand where no step reaches yet.
    fn elsewhere(&self, find: &str) -> usize {
        fn walk(all: &[Paragraph], find: &str, reached: bool, depth: usize) -> usize {
            all.iter()
                .map(|p| {
                    let own = if reached { 0 } else { matches(&p.text, find).len() };
                    let inner: usize = p
                        .controls
                        .iter()
                        .map(|c| match c {
                            Control::Table(t) => t.cells.iter().map(|c| walk(&c.paragraphs, find, reached && depth == 0, depth + 1)).sum(),
                            Control::Header(h) => walk(&h.paragraphs, find, false, 1),
                            Control::Footer(h) => walk(&h.paragraphs, find, false, 1),
                            Control::Footnote(h) => walk(&h.paragraphs, find, false, 1),
                            Control::Endnote(h) => walk(&h.paragraphs, find, false, 1),
                            Control::Shape(s) => s.drawing().and_then(|d| d.text_box.as_ref()).map_or(0, |b| walk(&b.paragraphs, find, false, 1)),
                            _ => 0,
                        })
                        .sum();
                    own + inner
                })
                .sum()
        }
        use rhwp::model::shape::ShapeObject;
        fn under_shape(s: &ShapeObject) -> Vec<Paragraph> {
            let own = match s {
                ShapeObject::Group(g) => g.caption.as_ref(),
                ShapeObject::Picture(p) => p.caption.as_ref(),
                other => other.drawing().and_then(|d| d.caption.as_ref()),
            };
            let mut all = own.map_or(vec![], |c| c.paragraphs.clone());
            if let ShapeObject::Group(g) = s {
                all.extend(g.children.iter().flat_map(under_shape));
            }
            all
        }
        let captions = |c: &Control| match c {
            Control::Table(t) => t.caption.as_ref().map(|c| c.paragraphs.clone()),
            Control::Picture(p) => p.caption.as_ref().map(|c| c.paragraphs.clone()),
            Control::Shape(s) => Some(under_shape(s)),
            _ => None,
        };
        let all = &self.core.document().sections;
        let under: usize = all.iter().flat_map(|s| &s.paragraphs).flat_map(|p| &p.controls).filter_map(captions).map(|p| walk(&p, find, false, 1)).sum();
        under + all.iter().map(|s| walk(&s.paragraphs, find, true, 0)).sum::<usize>()
    }

    // ---------------------------------------------------------------- looks

    fn letter_props(&mut self, look: &Look) -> Say<(String, Vec<(&'static str, String)>)> {
        let mut props = serde_json::Map::new();
        let mut want = Vec::new();
        for (key, name, v) in [("bold", "굵게", look.bold), ("italic", "기울임", look.italic), ("underline", "밑줄", look.underline), ("strikethrough", "취소선", look.strike)] {
            if let Some(v) = v {
                props.insert(key.into(), v.into());
                want.push((name, v.to_string()));
            }
        }
        if let Some(size) = look.size {
            if !(1.0..=500.0).contains(&size) {
                return Err("글자 크기는 1에서 500pt 사이입니다".into());
            }
            props.insert("fontSize".into(), ((size * 100.0).round() as i32).into());
            want.push(("크기", ((size * 100.0).round() as i32).to_string()));
        }
        if let Some(c) = &look.color {
            let c = hash_color(c)?;
            props.insert("textColor".into(), c.clone().into());
            want.push(("색", c));
        }
        if let Some(name) = look.font.as_deref().map(str::trim) {
            if name.is_empty() {
                return Err("글꼴 이름이 비어 있습니다".into());
            }
            props.insert("fontIds".into(), json!(self.font_ids(name)));
            let doc = self.core.document();
            let known = |l: usize| doc.doc_info.font_faces.get(l).map_or(0, Vec::len);
            if doc.doc_info.char_shapes.iter().any(|c| (0..7).any(|l| c.font_ids[l] as usize >= known(l) && c.font_ids[l] > 0)) && !(0..7).all(|l| doc.doc_info.font_faces.get(l).is_some_and(|f| f.iter().any(|f| f.name == name))) {
                return Err("글꼴 목록이 깨진 문서라 새 글꼴을 더하면 다른 글의 글꼴까지 바뀝니다. 글꼴은 바꾸지 않습니다".into());
            }
            want.push(("글꼴", name.to_string()));
        }
        Ok((Value::Object(props).to_string(), want))
    }
    /// The font's number in each of the seven lists; put into those that do not have it.
    fn font_ids(&mut self, name: &str) -> Vec<u16> {
        let info = &mut self.core.document_mut().doc_info;
        while info.font_faces.len() < 7 {
            info.font_faces.push(vec![]);
        }
        let mut added = false;
        let ids = info.font_faces[..7]
            .iter_mut()
            .map(|list| {
                list.iter().position(|f| f.name == name).unwrap_or_else(|| {
                    added = true;
                    list.push(rhwp::model::style::Font { name: name.into(), ..Default::default() });
                    list.len() - 1
                }) as u16
            })
            .collect();
        if added {
            info.raw_stream = None;
        }
        ids
    }
    fn para_props(look: &Look) -> Say<(String, Vec<(&'static str, String)>)> {
        let mut props = serde_json::Map::new();
        let mut want = Vec::new();
        if let Some(a) = look.align {
            let word = match a {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
                Align::Justify => "justify",
            };
            props.insert("alignment".into(), word.into());
            want.push(("정렬", word.into()));
        }
        if let Some(v) = look.line_spacing {
            if !(50..=500).contains(&v) {
                return Err("줄 간격은 50에서 500% 사이입니다".into());
            }
            props.insert("lineSpacing".into(), v.into());
            props.insert("lineSpacingType".into(), "Percent".into());
            want.push(("줄 간격", v.to_string()));
        }
        if let Some(v) = look.keep_next {
            props.insert("keepWithNext".into(), v.into());
            want.push(("다음 문단과 함께", v.to_string()));
        }
        // The file keeps these at twice their size.
        for (key, name, v) in [("indent", "첫 줄 들여쓰기", look.indent), ("marginLeft", "왼쪽 여백", look.left), ("spacingBefore", "문단 위", look.space_before), ("spacingAfter", "문단 아래", look.space_after)] {
            if let Some(v) = v {
                if !(-200.0..=400.0).contains(&v) {
                    return Err(format!("{name} 값이 너무 큽니다 (pt로 적습니다)"));
                }
                let v = (v * 200.0).round() as i32;
                props.insert(key.into(), v.into());
                want.push((name, v.to_string()));
            }
        }
        Ok((Value::Object(props).to_string(), want))
    }
    /// Is every letter of the stretch, and the paragraph, as it was wanted?
    fn has_look(&self, p: &Paragraph, range: std::ops::Range<usize>, letters: &[(&'static str, String)], para: &[(&'static str, String)]) -> Say<()> {
        let doc = self.core.document();
        for i in range {
            let c = char_shape(doc, look::shape_at(p, i)).ok_or("글자 모양이 없습니다")?;
            for (name, want) in letters {
                let now = match *name {
                    "굵게" => c.bold.to_string(),
                    "기울임" => c.italic.to_string(),
                    "밑줄" => (c.underline_type != UnderlineType::None).to_string(),
                    "취소선" => c.strikethrough.to_string(),
                    "크기" => c.base_size.to_string(),
                    "색" => look::color(c.text_color),
                    _ => (0..7).map(|l| look::font(doc, c, l)).find(|f| f != want).unwrap_or(want.clone()),
                };
                if now != *want {
                    return Err(format!("{} 바뀌지 않았습니다 ({want}이어야 하는데 {now})", is(name)));
                }
            }
        }
        let s = para_shape(doc, p.para_shape_id).ok_or("문단 모양이 없습니다")?;
        for (name, want) in para {
            let now = match *name {
                "정렬" => match s.alignment {
                    Alignment::Left => "left".into(),
                    Alignment::Center => "center".into(),
                    Alignment::Right => "right".into(),
                    Alignment::Justify => "justify".into(),
                    other => format!("{other:?}"),
                },
                "줄 간격" => s.line_spacing.to_string(),
                "첫 줄 들여쓰기" => s.indent.to_string(),
                "왼쪽 여백" => s.margin_left.to_string(),
                "문단 위" => s.spacing_before.to_string(),
                "다음 문단과 함께" => (s.attr1 & 1 << 17 != 0).to_string(),
                _ => s.spacing_after.to_string(),
            };
            if now != *want {
                return Err(format!("{} 바뀌지 않았습니다 ({want}이어야 하는데 {now})", is(name)));
            }
        }
        Ok(())
    }
    /// The part of a text that is meant: all of it, or words that stand in it once.
    fn part(text: &str, words: Option<&str>) -> Say<std::ops::Range<usize>> {
        let Some(w) = words else { return Ok(0..text.chars().count()) };
        let hits = matches(text, w);
        match hits[..] {
            [at] => Ok(at..at + w.chars().count()),
            [] => Err(format!("「{}」을 찾지 못했습니다", short(w))),
            _ => Err(format!("「{}」이 {}번 나옵니다. 앞뒤 글을 더 적어 하나로 좁힙니다", short(w), hits.len())),
        }
    }
    fn look_at(&mut self, key: u32, look: &Look, words: Option<&str>) -> Say<()> {
        if look.fill.is_some() {
            return Err("바탕색(fill)은 표의 칸에만 씁니다".into());
        }
        let s = self.spot(key)?;
        self.touched.insert(key);
        self.reframed.insert(key);
        let (letters, want_letters) = self.letter_props(look)?;
        let (para, want_para) = Self::para_props(look)?;
        let range = Self::part(&self.para(s).text, words)?;
        if look.letters() {
            if range.is_empty() {
                // An empty line has a look too, that of what will be typed there. The engine gives one
                // only to letters: put one in, and take it out again.
                self.core.insert_text_native(s.sec, s.para, 0, "가").map_err(e)?;
                self.core.apply_char_format_native(s.sec, s.para, 0, 1, &letters).map_err(e)?;
                self.core.delete_text_native(s.sec, s.para, 0, 1).map_err(e)?;
            } else {
                self.core.apply_char_format_native(s.sec, s.para, range.start, range.end, &letters).map_err(e)?;
            }
        }
        if look.paragraph() {
            self.core.apply_para_format_native(s.sec, s.para, &para).map_err(e)?;
        }
        let range = if range.is_empty() { 0..1 } else { range };
        self.has_look(self.para(s), range, &want_letters, &want_para).map_err(|why| format!("p{key}: {why}"))
    }
    fn look_at_cell(&mut self, t: usize, r: u16, c: u16, look: &Look, words: Option<&str>) -> Say<()> {
        let s = self.cell(t, r, c)?;
        self.touched_cells.insert((t, r, c));
        self.touch_table(t);
        self.cell_look(t, s, look, words).map_err(|why| format!("t{}r{r}c{c}: {why}", t + 1))
    }
    fn cell_look(&mut self, t: usize, s: CellSpot, look: &Look, words: Option<&str>) -> Say<()> {
        let (sec, para, ctrl) = (s.host.sec, s.host.para, s.ctrl);
        let (letters, want_letters) = self.letter_props(look)?;
        let (shape, want_para) = Self::para_props(look)?;
        let count = self.cell_model(s).paragraphs.len();
        let mut found = 0;
        for i in 0..count {
            let text = self.cell_model(s).paragraphs[i].text.clone();
            let range = match (words, Self::part(&text, words)) {
                (_, Ok(r)) => r,
                (Some(w), Err(why)) if !matches(&text, w).is_empty() => return Err(why),
                _ => continue,
            };
            found += 1;
            if look.letters() && range.is_empty() {
                self.core.insert_text_in_cell_native(sec, para, ctrl, s.index, i, 0, "가").map_err(e)?;
                self.core.apply_char_format_in_cell_native(sec, para, ctrl, s.index, i, 0, 1, &letters).map_err(e)?;
                self.core.delete_text_in_cell_native(sec, para, ctrl, s.index, i, 0, 1).map_err(e)?;
            } else if look.letters() {
                self.core.apply_char_format_in_cell_native(sec, para, ctrl, s.index, i, range.start, range.end, &letters).map_err(e)?;
            }
            let range = if range.is_empty() { 0..1 } else { range };
            if look.paragraph() {
                self.core.apply_para_format_in_cell_native(sec, para, ctrl, s.index, i, &shape).map_err(e)?;
            }
            self.has_look(&self.cell_model(s).paragraphs[i], range, &want_letters, &want_para)?;
        }
        if found == 0 {
            return Err(format!("「{}」을 찾지 못했습니다", short(words.unwrap_or_default())));
        }
        if let Some(f) = &look.fill {
            let f = hash_color(f)?;
            self.paint(s, &f);
            let now = look::fill_color(self.core.document(), self.cell_model(s).border_fill_id);
            if now.as_deref() != Some(&f) {
                return Err(format!("바탕색이 바뀌지 않았습니다 ({f}이어야 하는데 {})", now.unwrap_or("없음".into())));
            }
        }
        self.grid(t).map(|_| ())
    }

    /// Not with the engine's own call: that one changes the borders of the neighbours too.
    fn paint(&mut self, s: CellSpot, color: &str) {
        let n = u32::from_str_radix(&color[1..], 16).expect("checked");
        let bgr = (n & 255) << 16 | n & 0xff00 | n >> 16;
        let old = self.cell_model(s).border_fill_id;
        let doc = self.core.document_mut();
        let all = &mut doc.doc_info.border_fills;
        let mut new = (old as usize).checked_sub(1).and_then(|i| all.get(i)).cloned().unwrap_or_default();
        new.raw_data = None;
        new.fill = rhwp::model::style::Fill {
            fill_type: rhwp::model::style::FillType::Solid,
            solid: Some(rhwp::model::style::SolidFill { background_color: bgr, pattern_color: 0, pattern_type: -1 }),
            ..Default::default()
        };
        // Many cells of one colour share one entry.
        let same = |b: &rhwp::model::style::BorderFill| format!("{:?}", rhwp::model::style::BorderFill { raw_data: None, ..b.clone() }) == format!("{new:?}");
        let id = all.iter().position(same).unwrap_or_else(|| {
            all.push(new.clone());
            all.len() - 1
        });
        doc.doc_info.raw_stream = None;
        let section = &mut doc.sections[s.host.sec];
        section.raw_stream = None;
        if let Control::Table(t) = &mut section.paragraphs[s.host.para].controls[s.ctrl] {
            t.cells[s.index].border_fill_id = id as u16 + 1;
        }
    }

    // ---------------------------------------------------------------- tables

    fn reframe(&mut self, t: usize) {
        if let Some(g) = &self.grids[t] {
            self.reframed.insert(g.host);
        }
    }
    fn touch_table(&mut self, t: usize) {
        self.touched_tables.insert(t);
        if let Some(g) = &self.grids[t] {
            self.touched.insert(g.host);
        }
    }
    /// The cell that is now at this row and column may change.
    fn touch_now(&mut self, t: usize, row: u16, col: u16) {
        self.touch_table(t);
        if let Some(g) = &self.grids[t]
            && let (Some(Some(r)), Some(Some(c))) = (g.rows.get(row as usize), g.cols.get(col as usize))
        {
            self.touched_cells.insert((t, *r, *c));
        }
    }
    fn touch_block(&mut self, t: usize, a: (u16, u16), b: (u16, u16)) {
        for r in a.0..=b.0 {
            for c in a.1..=b.1 {
                self.touch_now(t, r, c);
            }
        }
    }
    fn write_cell(&mut self, t: usize, r: u16, c: u16, text: &str) -> Say<()> {
        let s = self.cell(t, r, c)?;
        self.touched_cells.insert((t, r, c));
        self.touch_table(t);
        self.fill_cell(t, s, text).map_err(|why| format!("t{}r{r}c{c}: {why}", t + 1))
    }
    fn fill_cell(&mut self, t: usize, s: CellSpot, text: &str) -> Say<()> {
        let (sec, para, ctrl, cell) = (s.host.sec, s.host.para, s.ctrl, s.index);
        self.touch_now(t, s.row, s.col);
        let things: Vec<&str> = self.cell_model(s).paragraphs.iter().flat_map(objects).collect();
        if !things.is_empty() {
            return Err(format!("칸에 {} 들어 있어 글을 통째로 바꾸지 않습니다. 바꿀 낱말만 replace로 적습니다", is(&things.join(", "))));
        }
        while self.cell_model(s).paragraphs.len() > 1 {
            let last = self.cell_model(s).paragraphs.len() - 1;
            let n = len(&self.cell_model(s).paragraphs[last]);
            if n > 0 {
                self.core.delete_text_in_cell_native(sec, para, ctrl, cell, last, 0, n).map_err(e)?;
            }
            self.core.merge_paragraph_in_cell_native(sec, para, ctrl, cell, last).map_err(e)?;
            if self.cell_model(s).paragraphs.len() != last {
                return Err("칸 안의 문단이 합쳐지지 않았습니다".into());
            }
        }
        let n = len(&self.cell_model(s).paragraphs[0]);
        for (i, line) in text.split('\n').enumerate() {
            let size = line.chars().count();
            if i > 0 {
                let end = len(&self.cell_model(s).paragraphs[i - 1]);
                self.core.split_paragraph_in_cell_native(sec, para, ctrl, cell, i - 1, end, None).map_err(e)?;
            }
            if i == 0 && n > 0 {
                self.core.insert_text_in_cell_native(sec, para, ctrl, cell, 0, 1, line).map_err(e)?;
                if n > 1 {
                    self.core.delete_text_in_cell_native(sec, para, ctrl, cell, 0, 1 + size, n - 1).map_err(e)?;
                }
                self.core.delete_text_in_cell_native(sec, para, ctrl, cell, 0, 0, 1).map_err(e)?;
            } else if size > 0 {
                self.core.insert_text_in_cell_native(sec, para, ctrl, cell, i, 0, line).map_err(e)?;
            }
        }
        let now = look::cell_text(self.cell_model(s));
        if now != text {
            return Err(format!("칸의 글이 「{}」이어야 하는데 「{}」입니다", short(text), short(&now)));
        }
        Ok(())
    }
    fn body_width(&self, sec: usize) -> u32 {
        let d = &self.core.document().sections[sec].section_def.page_def;
        d.width.saturating_sub(d.margin_left + d.margin_right).max(7200)
    }
    fn table(&mut self, after: &Option<String>, before: &Option<String>, rows: &[Vec<String>], widths: Option<&[f64]>, header: bool) -> Say<usize> {
        let cols = rows.first().map_or(0, Vec::len);
        if cols == 0 || cols > 64 || rows.len() > 300 || rows.iter().any(|r| r.len() != cols) {
            return Err("표의 모든 줄에 같은 수의 칸을 적습니다 (칸 64개, 줄 300개까지)".into());
        }
        let key = self.plain_room(after, before)?;
        let s = self.spot(key)?;
        let total = self.body_width(s.sec) - 2 * 283;
        let count = self.keys[s.sec].len();
        // In a paragraph that carries the page setup the engine forgets that a section begins there.
        let breaks = { let p = self.para(s); (p.column_type, p.raw_break_type) };
        self.core.create_table_ex_native(s.sec, s.para, 0, rows.len() as u16, cols as u16, false, None, None).map_err(e)?;
        let p = &mut self.core.document_mut().sections[s.sec].paragraphs[s.para];
        (p.column_type, p.raw_break_type) = breaks;
        self.touched.insert(key);
        // The engine puts an empty line behind a table. It stays only at the very end.
        let doc = self.core.document();
        if doc.sections[s.sec].paragraphs.len() != count + 1 || tables(self.para(s)).count() != 1 {
            return Err("표가 예상한 자리에 들어가지 않았습니다".into());
        }
        let extra = self.next;
        self.next += 1;
        self.keys[s.sec].insert(s.para + 1, extra);
        let base = self.base[&key].clone();
        self.base.insert(extra, base);
        if s.para + 2 < self.keys[s.sec].len() {
            self.remove(extra)?;
        } else {
            self.tail = Some(extra);
        }
        let number = self.grids.len();
        self.grids.push(Some(Grid { host: key, nth: 0, rows: (1..=rows.len() as u16).map(Some).collect(), cols: (1..=cols as u16).map(Some).collect() }));
        // so that `t5` can be said of it
        self.was_cells.insert((number, 0, 0), String::new());
        self.touched_cells.insert((number, 0, 0));
        if let Some(w) = widths {
            self.widths(number, w, total)?;
        }
        for (r, line) in rows.iter().enumerate() {
            for (c, text) in line.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
                self.write_cell(number, r as u16 + 1, c as u16 + 1, &clean(text)?)?;
            }
        }
        if header {
            let (_, host, ctrl, _) = self.grid(number)?;
            let Control::Table(t) = &mut self.core.document_mut().sections[host.sec].paragraphs[host.para].controls[ctrl] else { unreachable!("a table") };
            t.repeat_header = true;
            t.raw_table_record_attr |= 4;
            t.cells.iter_mut().filter(|c| c.row == 0).for_each(|c| c.set_header(true));
        }
        Ok(number)
    }
    /// The width of every column now; of a column that only merged cells cover, its even share.
    fn col_widths(t: &Table) -> Vec<u32> {
        let mut w = vec![0u32; t.col_count as usize];
        let mut cells: Vec<_> = t.cells.iter().collect();
        cells.sort_by_key(|c| c.col_span);
        for c in cells {
            let cols = c.col as usize..(c.col + c.col_span.max(1)) as usize;
            let open: Vec<usize> = cols.clone().filter(|i| w[*i] == 0).collect();
            let rest = c.width.saturating_sub(w[cols].iter().sum());
            open.iter().for_each(|i| w[*i] = (rest / open.len() as u32).max(1));
        }
        w
    }
    /// The engine gets the declared width of a table wrong after many steps; the cells are right.
    fn set_width(&mut self, t: usize, width: u32) -> Say<()> {
        let (_, host, ctrl, _) = self.grid(t)?;
        let section = &mut self.core.document_mut().sections[host.sec];
        section.raw_stream = None;
        let Control::Table(m) = &mut section.paragraphs[host.para].controls[ctrl] else { unreachable!("a table") };
        m.common.width = width;
        if let Some(b) = m.raw_ctrl_data.get_mut(12..16) {
            b.copy_from_slice(&width.to_le_bytes());
        }
        Ok(())
    }
    /// Shares of `total` for every column of a table.
    fn widths(&mut self, t: usize, shares: &[f64], total: u32) -> Say<()> {
        let (_, host, ctrl, model) = self.grid(t)?;
        let cols = model.col_count as usize;
        if shares.len() != cols || shares.iter().any(|x| *x <= 0.0 || !x.is_finite()) {
            return Err(format!("widths에는 칸 {cols}개의 폭을 비율로 적습니다"));
        }
        let sum: f64 = shares.iter().sum();
        let want: Vec<u32> = shares.iter().map(|x| (x / sum * total as f64) as u32).collect();
        // Forms have columns that are nearly nothing: only what would be narrow and was not is a mistake.
        if want.iter().zip(Self::col_widths(model)).any(|(w, was)| *w < 600 && was >= 1200) || want.contains(&0) {
            return Err("너무 좁은 칸이 생깁니다 (2mm보다 좁음)".into());
        }
        self.touch_table(t);
        self.reframe(t);
        self.core.set_table_column_widths_native(host.sec, host.para, ctrl, want.clone()).map_err(e)?;
        self.set_width(t, want.iter().sum())?;
        for c in &self.grid(t)?.3.cells {
            let width: u32 = want[c.col as usize..(c.col + c.col_span.max(1)) as usize].iter().sum();
            if c.width.abs_diff(width) > 8 {
                return Err(format!("칸 폭이 바뀌지 않았습니다 ({width}이어야 하는데 {})", c.width));
            }
        }
        Ok(())
    }
    fn grow(&mut self, at: &str, after: Option<u16>, before: Option<u16>, lines: &[Vec<String>], look: Option<&Look>, rows: bool) -> Say<()> {
        let Place::Table(t) = self.place(at)? else { return Err("표 번호를 적습니다 (t1)".into()) };
        if lines.is_empty() || lines.len() > 1000 {
            return Err("넣을 줄이나 칸을 적습니다".into());
        }
        let (n, behind) = match (after, before) {
            (Some(n), None) => (n, true),
            (None, Some(n)) => (n, false),
            _ => return Err("after와 before 가운데 하나를 적습니다 (처음 본 줄이나 칸 번호)".into()),
        };
        self.touch_table(t);
        let wide = self.grid(t)?.3.common.width;
        for (i, line) in lines.iter().enumerate() {
            // A row that was split in two has its number twice: behind means behind the last.
            let g = self.grid(t)?.0;
            let all = if rows { &g.rows } else { &g.cols };
            let base = if behind { all.iter().rposition(|x| *x == Some(n)) } else { all.iter().position(|x| *x == Some(n)) };
            let base = base.ok_or_else(|| format!("표에 {n}번째 {}이 없습니다 (처음 본 번호로 적습니다)", if rows { "줄" } else { "칸" }))? as u16;
            // Behind row n and behind what was put there before.
            let (anchor, below) = if behind { (base + i as u16, true) } else { (base, false) };
            let (_, host, ctrl, model) = self.grid(t)?;
            let (r0, c0) = (model.row_count, model.col_count);
            let done = if rows {
                self.core.insert_table_row_native(host.sec, host.para, ctrl, anchor, below)
            } else {
                self.core.insert_table_column_native(host.sec, host.para, ctrl, anchor, below)
            };
            done.map_err(e)?;
            let new = anchor as usize + below as usize;
            let g = self.grids[t].as_mut().expect("a table that is there");
            if rows { g.rows.insert(new, None) } else { g.cols.insert(new, None) }
            let (.., model) = self.grid(t)?;
            if (model.row_count + model.col_count) != r0 + c0 + 1 {
                return Err("줄이나 칸이 하나만 늘지 않았습니다".into());
            }
            let mut cells: Vec<(u16, u16)> = model.cells.iter().map(|c| (c.row, c.col)).filter(|c| if rows { c.0 as usize == new } else { c.1 as usize == new }).collect();
            cells.sort();
            if cells.len() < line.len() {
                return Err(format!("새 {}에는 칸이 {}개인데 글이 {}개입니다 (합친 칸이 있습니다)", if rows { "줄" } else { "칸" }, cells.len(), line.len()));
            }
            for (i, (row, col)) in cells.into_iter().enumerate() {
                let s = self.cell_now(t, row, col)?;
                self.fill_cell(t, s, &clean(line.get(i).map_or("", String::as_str))?)?;
                if let Some(l) = look {
                    self.cell_look(t, s, l, None)?;
                }
            }
        }
        if rows {
            self.set_width(t, wide)?;
        } else {
            // More columns in the same width: a table that was as wide as the page stays so.
            let shares: Vec<f64> = Self::col_widths(self.grid(t)?.3).into_iter().map(f64::from).collect();
            self.widths(t, &shares, wide)?;
        }
        Ok(())
    }
    fn shrink(&mut self, at: &str, from: u16, to: u16, rows: bool, with_objects: bool) -> Say<String> {
        let Place::Table(t) = self.place(at)? else { return Err("표 번호를 적습니다 (t1)".into()) };
        if to < from {
            return Err("작은 번호부터 적습니다".into());
        }
        let mut was = Vec::new();
        let mut half: Vec<String> = Vec::new();
        let (wide, mut gone) = (self.grid(t)?.3.common.width, 0);
        // A row that was split in two has its number twice, and goes as a whole.
        let g = self.grid(t)?.0;
        let numbers: Vec<u16> = (if rows { &g.rows } else { &g.cols }).iter().filter_map(|x| x.filter(|x| (from..=to).contains(x))).collect();
        if let Some(n) = (from..=to).find(|n| !numbers.contains(n)) {
            return Err(format!("표에 {n}번째 {}이 없습니다 (처음 본 번호로 적습니다)", if rows { "줄" } else { "칸" }));
        }
        for n in numbers {
            let i = if rows { self.row(t, n)? } else { self.col(t, n)? };
            let (g, host, ctrl, model) = self.grid(t)?;
            if !rows {
                gone += Self::col_widths(model)[i as usize];
            }
            if (if rows { g.rows.len() } else { g.cols.len() }) == 1 {
                return Err("표가 통째로 사라집니다. delete_table을 씁니다".into());
            }
            let mut hit = Vec::new();
            for c in &model.cells {
                let (start, span) = if rows { (c.row, c.row_span) } else { (c.col, c.col_span) };
                if (start..start + span.max(1)).contains(&i) {
                    if span > 1 && !look::cell_text(c).trim().is_empty() {
                        half.push(look::cell_text(c));
                    }
                    hit.push((c.row, c.col));
                    if span <= 1 {
                        let things: Vec<&str> = c.paragraphs.iter().flat_map(objects).collect();
                        if !things.is_empty() && !with_objects {
                            return Err(format!("지울 {}에 {} 들어 있어 함께 지워집니다. 그래도 지우려면 with_objects를 true로 적습니다", if rows { "줄" } else { "칸" }, is(&things.join(", "))));
                        }
                        was.push(look::cell_text(c));
                    }
                }
            }
            let kept: Vec<String> = model.cells.iter().filter(|c| (if rows { c.row_span } else { c.col_span }) > 1 && hit.contains(&(c.row, c.col))).map(look::cell_text).collect();
            hit.iter().for_each(|h| self.touch_now(t, h.0, h.1));
            self.touch_table(t);
            let done = if rows { self.core.delete_table_row_native(host.sec, host.para, ctrl, i) } else { self.core.delete_table_column_native(host.sec, host.para, ctrl, i) };
            done.map_err(e)?;
            let g = self.grids[t].as_mut().expect("a table that is there");
            if rows { g.rows.remove(i as usize) } else { g.cols.remove(i as usize) };
            let (.., model) = self.grid(t)?;
            let now: Vec<String> = model.cells.iter().map(look::cell_text).collect();
            if let Some(k) = kept.iter().find(|k| !now.contains(k)) {
                return Err(format!("합친 칸 「{}」의 글까지 사라집니다. 먼저 칸을 나누거나 글을 옮깁니다", short(k)));
            }
        }
        let left: Vec<String> = self.grid(t)?.3.cells.iter().map(look::cell_text).collect();
        half.dedup();
        for h in half.iter().filter(|h| left.contains(h)) {
            self.notes.push(format!("{at}: 지운 자리에 걸친 합친 칸 「{}」은 줄어든 채 남습니다", short(h)));
        }
        if rows {
            self.set_width(t, wide)?;
        } else {
            let shares: Vec<f64> = Self::col_widths(self.grid(t)?.3).into_iter().map(f64::from).collect();
            self.widths(t, &shares, wide.saturating_sub(gone).max(1))?;
        }
        Ok(was.join(" | "))
    }
    fn split(&mut self, t: usize, r: u16, c: u16, rows: Option<u16>, cols: Option<u16>) -> Say<()> {
        let s = self.cell(t, r, c)?;
        let (span_r, span_c) = { let m = self.cell_model(s); (m.row_span.max(1), m.col_span.max(1)) };
        self.touch_block(t, (s.row, s.col), (s.row + span_r - 1, s.col + span_c - 1));
        let words = look::cell_text(self.cell_model(s));
        let wide = self.grid(t)?.3.common.width;
        let (sec, para, ctrl) = (s.host.sec, s.host.para, s.ctrl);
        let before = self.grid(t)?.3.cells.len();
        match (rows, cols) {
            (None, None) => {
                if span_r == 1 && span_c == 1 {
                    return Err("합친 칸이 아닙니다. 몇으로 나눌지 rows와 cols에 적습니다".into());
                }
                self.core.split_table_cell_native(sec, para, ctrl, s.row, s.col).map_err(e)?;
            }
            _ => {
                let (n, m) = (rows.unwrap_or(1), cols.unwrap_or(1));
                if n * m < 2 || n > 50 || m > 50 {
                    return Err("rows와 cols에 나눌 수를 적습니다 (합쳐서 2 이상, 각각 50까지)".into());
                }
                if span_r > 1 || span_c > 1 {
                    return Err("합친 칸은 먼저 rows와 cols 없이 나눈 뒤 다시 나눕니다".into());
                }
                let (r0, c0) = { let m = self.grid(t)?.3; (m.row_count, m.col_count) };
                self.core.split_table_cell_into_native(sec, para, ctrl, s.row, s.col, n, m, true, false).map_err(e)?;
                let Control::Table(now) = &self.para(s.host).controls[ctrl] else { return Err("표를 찾지 못했습니다".into()) };
                let (dr, dc) = (now.row_count - r0, now.col_count - c0);
                let g = self.grids[t].as_mut().expect("a table that is there");
                (0..dr).for_each(|_| g.rows.insert(s.row as usize + 1, g.rows[s.row as usize]));
                (0..dc).for_each(|_| g.cols.insert(s.col as usize + 1, g.cols[s.col as usize]));
            }
        }
        let (.., now) = self.grid(t)?;
        if now.cells.len() <= before || !now.cells.iter().any(|x| look::cell_text(x) == words) {
            return Err("칸이 나뉘지 않았거나 글이 사라졌습니다".into());
        }
        self.set_width(t, wide)
    }

    // ---------------------------------------------------------------- pictures

    fn picture(&mut self, after: &Option<String>, before: &Option<String>, image: &Image, width_mm: Option<f64>, align: Align, alt: &str) -> Say<u32> {
        let key = self.plain_room(after, before)?;
        let s = self.spot(key)?;
        self.touched.insert(key);
        let page = self.body_width(s.sec);
        let ratio = image.height as f64 / image.width as f64;
        let wide = match width_mm {
            Some(w) if !(1.0..=2000.0).contains(&w) => return Err("그림 폭은 mm로 적습니다".into()),
            Some(w) => (w / 25.4 * 7200.0) as u32,
            None => image.width.saturating_mul(75).min(page),
        };
        if wide > page {
            return Err(format!("그림 폭 {:.0}mm가 글이 들어가는 폭 {:.0}mm보다 넓습니다", mm(wide), mm(page)));
        }
        let d = &self.core.document().sections[s.sec].section_def.page_def;
        let tall = d.height.saturating_sub(d.margin_top + d.margin_bottom + d.margin_header + d.margin_footer).max(7200);
        let (mut w, mut h) = (wide, (wide as f64 * ratio) as u32);
        if h > tall {
            if width_mm.is_some() {
                return Err("그림이 한 쪽보다 깁니다. 폭을 줄여 주세요".into());
            }
            (w, h) = ((tall as f64 / ratio) as u32, tall);
        }
        let count = self.keys[s.sec].len();
        self.core.insert_picture_native(s.sec, s.para, 0, &[], &image.bytes, w, h, image.width, image.height, image.ext, alt, None, None).map_err(e)?;
        if self.core.document().sections[s.sec].paragraphs.len() != count {
            return Err("그림을 넣으면서 문단 수가 달라졌습니다".into());
        }
        let find = |p: &Paragraph| p.controls.iter().position(|c| matches!(c, Control::Picture(_)));
        let ctrl = find(self.para(s)).ok_or("그림이 예상한 문단에 들어가지 않았습니다")?;
        // In the line like a letter: a loose picture would lie over the text at the corner of the page.
        self.core.set_picture_properties_native(s.sec, s.para, ctrl, "{\"treatAsChar\":true}").map_err(e)?;
        self.core.apply_para_format_native(s.sec, s.para, &Self::para_props(&Look { align: Some(align), ..Default::default() })?.0).map_err(e)?;
        let p = self.para(s);
        let Some(Control::Picture(now)) = find(p).map(|i| &p.controls[i]) else { return Err("그림이 사라졌습니다".into()) };
        if !now.common.treat_as_char || (now.common.width, now.common.height) != (w, h) {
            return Err("그림의 자리나 크기가 부탁과 다릅니다".into());
        }
        let kept = self.core.get_control_image_data_native(s.sec, s.para, &[], find(p).expect("found")).map_err(e)?;
        if kept != image.bytes {
            return Err("넣은 그림이 원래 그림과 다릅니다".into());
        }
        Ok(key)
    }
}

/// Where the words begin, counted in letters; no overlaps.
fn matches(text: &str, words: &str) -> Vec<usize> {
    if words.is_empty() {
        return vec![];
    }
    text.match_indices(words).map(|(i, _)| text[..i].chars().count()).collect()
}
