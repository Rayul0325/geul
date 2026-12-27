//! What a file holds, counted straight from its bytes. It compares any two files, also of different
//! formats. An earlier program by the same author, in TypeScript, counts the same way; its answers
//! are the ones that tests/fidelity.rs holds this one against.
use crate::error::{Code, Error, Result};
use crate::hwp::{self, Container, tag};
use crate::inflate::Budget;
use crate::sha256_hex;
use crate::xml::{self, Event, Scanner, attr, local};
use crate::zip::Archive;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const KINDS: [(&str, &str); 26] = [
    ("paragraphs", "문단"),
    ("tables", "표"),
    ("equations", "수식"),
    ("pictures", "그림"),
    ("ole", "OLE 개체"),
    ("charts", "차트"),
    ("drawings", "도형"),
    ("textArt", "글맵시"),
    ("video", "동영상"),
    ("headers", "머리말"),
    ("footers", "꼬리말"),
    ("footnotes", "각주"),
    ("endnotes", "미주"),
    ("fields", "필드"),
    ("bookmarks", "책갈피"),
    ("hiddenComments", "숨은 설명"),
    ("autoNumbers", "자동 번호"),
    ("newNumbers", "새 번호"),
    ("pageNumberPositions", "쪽 번호"),
    ("pageHides", "감추기"),
    ("indexMarks", "찾아보기 표시"),
    ("pageNumberControls", "쪽 번호 제어"),
    ("forms", "양식 개체"),
    ("ruby", "덧말"),
    ("charOverlaps", "글자 겹침"),
    ("unknownControls", "모르는 개체"),
];

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub format: String,
    pub kinds: BTreeMap<&'static str, u32>,
    pub non_editable: u32,
    pub fonts: Vec<String>,
    pub text_sha256: String,
    pub text_chars: usize,
    pub equation_script_sha256: String,
    pub table_shape_sha256: String,
    pub bin_data_count: usize,
    pub bin_data_sha256: String,
    pub orphan_bin_data: u32,
    /// Paragraph texts in file order; not part of the digest output.
    #[serde(skip)]
    pub texts: Vec<String>,
}

#[derive(Default)]
struct Tally {
    kinds: BTreeMap<&'static str, u32>,
    texts: Vec<String>,
    scripts: Vec<String>,
    tables: Vec<String>,
    fonts: BTreeSet<Vec<u16>>,
    bins: Vec<String>,
    orphans: u32,
}

impl Tally {
    fn add(&mut self, kind: &'static str) {
        *self.kinds.entry(kind).or_default() += 1;
    }
    fn finish(mut self, format: &str) -> Inventory {
        for (k, _) in KINDS {
            self.kinds.entry(k).or_default();
        }
        let n = |k: &str| self.kinds[k];
        Inventory {
            format: format.into(),
            non_editable: n("ole") + n("textArt") + n("video") + n("unknownControls"),
            fonts: self.fonts.iter().map(|f| String::from_utf16_lossy(f)).collect(),
            text_sha256: multiset(&self.texts),
            text_chars: self.texts.iter().map(|t| t.encode_utf16().count()).sum(),
            equation_script_sha256: multiset(&self.scripts),
            table_shape_sha256: multiset(&self.tables),
            bin_data_count: self.bins.len(),
            bin_data_sha256: multiset(&self.bins),
            orphan_bin_data: self.orphans,
            texts: self.texts,
            kinds: self.kinds,
        }
    }
}

/// Order-independent digest; sorted by UTF-16 units, as JavaScript sorts.
fn multiset(items: &[String]) -> String {
    let mut v: Vec<(Vec<u16>, &str)> = items.iter().map(|s| (s.encode_utf16().collect(), s.as_str())).collect();
    v.sort();
    sha256_hex(v.iter().map(|x| x.1).collect::<Vec<_>>().join("\n").as_bytes())
}

pub fn of(bytes: &[u8]) -> Result<Inventory> {
    if bytes.starts_with(b"PK\x03\x04") { of_hwpx(bytes) } else { of_hwp(bytes) }
}

/// `<u32 length><compound file>` and the bare compound file are the same object.
fn bin_item(b: &[u8]) -> &[u8] {
    if b.len() > 12 && b[4..].starts_with(&hwp::CFB_SIGNATURE) && hwp::u32_at(b, 0) as usize == b.len() - 4 { &b[4..] } else { b }
}

fn plain_text(units: &[u16]) -> String {
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let c = units[i];
        if c < 32 {
            match c {
                9 | 10 => out.push(c),
                24 => out.push(0xad),
                30 => out.push(0xa0),
                31 => out.push(0x2007),
                _ => {}
            }
            i += if matches!(c, 0 | 10 | 13) || c >= 24 { 1 } else { 8 };
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf16_lossy(&out)
}

fn of_hwp(bytes: &[u8]) -> Result<Inventory> {
    let file = Container::open(bytes)?;
    file.refuse_encrypted()?;
    let mut budget = Budget::default();
    let mut t = Tally::default();
    let info = file.unpack("/DocInfo", &mut budget)?;
    let mut packing: BTreeMap<u32, u16> = BTreeMap::new();
    for r in hwp::records(&info)? {
        let d = &info[r.data];
        if r.tag == tag::FACE_NAME && d.len() >= 3 {
            let n = hwp::u16_at(d, 1) as usize;
            let units = hwp::u16s(&d[3..]);
            t.fonts.insert(units[..n.min(units.len())].to_vec());
        } else if r.tag == tag::BIN_DATA && d.len() >= 4 {
            let props = hwp::u16_at(d, 0);
            if matches!(props & 0xf, 1 | 2) {
                packing.insert(hwp::u16_at(d, 2) as u32, props >> 4 & 3);
            }
        }
    }
    let sections = file.section_paths();
    if sections.is_empty() {
        return Err(Error::broken("본문이 없습니다"));
    }
    for path in &sections {
        let stream = file.unpack(path, &mut budget)?;
        for r in hwp::records(&stream)? {
            let d = &stream[r.data];
            match r.tag {
                tag::PARA_HEADER => {
                    t.add("paragraphs");
                    t.texts.push(String::new());
                }
                tag::PARA_TEXT => {
                    if let Some(last) = t.texts.last_mut() {
                        *last = plain_text(&hwp::u16s(d));
                    }
                }
                tag::CTRL_HEADER => {
                    let id = hwp::four_cc(d);
                    match id.as_str() {
                        s if s.starts_with('%') => t.add("fields"),
                        "secd" | "cold" | "gso" => {}
                        "tbl" => t.add("tables"),
                        "eqed" => t.add("equations"),
                        "head" => t.add("headers"),
                        "foot" => t.add("footers"),
                        "fn" => t.add("footnotes"),
                        "en" => t.add("endnotes"),
                        "tcmt" => t.add("hiddenComments"),
                        "atno" => t.add("autoNumbers"),
                        "nwno" => t.add("newNumbers"),
                        "pgnp" => t.add("pageNumberPositions"),
                        "pghd" => t.add("pageHides"),
                        "bokm" => t.add("bookmarks"),
                        "idxm" => t.add("indexMarks"),
                        "pgct" => t.add("pageNumberControls"),
                        "tdut" => t.add("ruby"),
                        "tcps" => t.add("charOverlaps"),
                        "form" => t.add("forms"),
                        _ => t.add("unknownControls"),
                    }
                }
                tag::SHAPE_COMPONENT => match hwp::four_cc(d).as_str() {
                    "$pic" => t.add("pictures"),
                    "$ole" => t.add("ole"),
                    "$lin" | "$rec" | "$ell" | "$arc" | "$pol" | "$cur" | "$col" | "$con" => t.add("drawings"),
                    _ => {}
                },
                tag::EQEDIT if d.len() >= 6 => {
                    let units = hwp::u16s(&d[6..]);
                    let n = (hwp::u16_at(d, 4) as usize).min(units.len());
                    t.scripts.push(String::from_utf16_lossy(&units[..n]));
                }
                tag::TABLE if d.len() >= 8 => t.tables.push(format!("{}x{}", hwp::u16_at(d, 4), hwp::u16_at(d, 6))),
                tag::TEXTART => t.add("textArt"),
                tag::CHART_DATA => t.add("charts"),
                tag::VIDEO_DATA => t.add("video"),
                _ => {}
            }
        }
    }
    for (path, data) in &file.streams {
        let Some(name) = path.strip_prefix("/BinData/").filter(|n| !n.contains('/')) else { continue };
        let id = name.strip_prefix("BIN").and_then(|n| u32::from_str_radix(n.get(..4)?, 16).ok());
        let Some(&flag) = id.and_then(|id| packing.get(&id)) else {
            t.orphans += 1;
            continue;
        };
        let packed = flag == 1 || flag == 0 && file.compressed;
        let content = match packed.then(|| budget.inflate(data, path)) {
            Some(Ok((b, _))) => b,
            Some(Err(e)) if e.code == Code::TooLarge => return Err(e),
            _ => data.clone(), // stored in spite of the flag
        };
        t.bins.push(sha256_hex(bin_item(&content)));
    }
    Ok(t.finish("hwp"))
}

fn element_kind(name: &str) -> Option<&'static str> {
    Some(match name {
        "tbl" => "tables",
        "equation" => "equations",
        "pic" => "pictures",
        "ole" => "ole",
        "chart" => "charts",
        "line" | "rect" | "ellipse" | "arc" | "polygon" | "curve" | "connectLine" | "container" => "drawings",
        "textart" => "textArt",
        "video" => "video",
        "header" => "headers",
        "footer" => "footers",
        "footNote" => "footnotes",
        "endNote" => "endnotes",
        "fieldBegin" => "fields",
        "bookmark" => "bookmarks",
        "hiddenComment" => "hiddenComments",
        "autoNum" => "autoNumbers",
        "newNum" => "newNumbers",
        "pageNum" => "pageNumberPositions",
        "pageHiding" => "pageHides",
        "indexmark" => "indexMarks",
        "pageNumCtrl" => "pageNumberControls",
        "btn" | "radioBtn" | "checkBtn" | "comboBox" | "edit" | "listBox" | "scrollBar" => "forms",
        "dutmal" => "ruby",
        "compose" => "charOverlaps",
        _ => return None,
    })
}
const RUN_CHILDREN: [&str; 25] = [
    "t", "ctrl", "secPr", "tbl", "pic", "container", "ole", "equation", "line", "rect", "ellipse", "arc", "polygon", "curve",
    "connectLine", "textart", "compose", "dutmal", "btn", "radioBtn", "checkBtn", "comboBox", "edit", "listBox", "scrollBar",
];
const CTRL_CHILDREN: [&str; 15] = [
    "colPr", "fieldBegin", "fieldEnd", "bookmark", "header", "footer", "footNote", "endNote", "autoNum", "newNum", "pageNumCtrl",
    "pageHiding", "pageNum", "indexmark", "hiddenComment",
];

fn of_hwpx(bytes: &[u8]) -> Result<Inventory> {
    let zip = Archive::open(bytes)?;
    let mut budget = Budget::default();
    let mut files: Vec<(&str, Vec<u8>)> = Vec::new();
    for e in &zip.entries {
        files.push((&e.name, zip.read(e, &mut budget)?));
    }
    let get = |n: &str| files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).into_owned());
    if get("META-INF/manifest.xml").is_some_and(|m| m.to_ascii_lowercase().contains("encryption-data")) {
        return Err(Error::new(Code::Unsupported, "암호가 걸린 문서입니다"));
    }
    let numbered = |n: &str, stem: &str| {
        n.strip_prefix(stem).and_then(|r| r.strip_suffix(".xml")).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut t = Tally::default();
    let mut any = false;
    for (name, data) in &files {
        let section = numbered(name, "Contents/section");
        if section || numbered(name, "Contents/masterpage") {
            any |= section;
            scan_section(&String::from_utf8_lossy(data), &mut t)?;
        }
    }
    if !any {
        return Err(Error::broken("본문이 없습니다"));
    }
    let attrs = |src: &str, element: &str, name: &str| -> Result<Vec<String>> {
        let mut out = vec![];
        let mut scan = Scanner::new(src);
        while let Some(ev) = scan.next()? {
            if let Event::Start { name: n, span, .. } = ev
                && local(n) == element
            {
                out.extend(attr(src, &span, name));
            }
        }
        Ok(out)
    };
    if let Some(h) = get("Contents/header.xml") {
        t.fonts.extend(attrs(&h, "font", "face")?.iter().map(|f| f.encode_utf16().collect()));
    }
    let declared: BTreeSet<String> = match get("Contents/content.hpf") {
        Some(h) => attrs(&h, "item", "href")?.into_iter().collect(),
        None => BTreeSet::new(),
    };
    for (name, data) in &files {
        if !name.starts_with("BinData/") || name.ends_with('/') {
            continue;
        }
        if declared.contains(*name) {
            t.bins.push(sha256_hex(bin_item(data)));
        } else {
            t.orphans += 1;
        }
    }
    Ok(t.finish("hwpx"))
}

fn scan_section(src: &str, t: &mut Tally) -> Result<()> {
    let mut stack: Vec<&str> = vec![];
    let mut texts: Vec<String> = vec![];
    let (mut in_t, mut in_case) = (0usize, 0usize);
    let mut script: Option<String> = None;
    let mut scan = Scanner::new(src);
    while let Some(ev) = scan.next()? {
        match ev {
            Event::Text { span } if in_case == 0 => {
                if let Some(s) = &mut script {
                    s.push_str(&src[span.clone()]);
                }
                if in_t > 0
                    && let Some(p) = texts.last_mut()
                {
                    p.push_str(&xml::unescape(&src[span]));
                }
            }
            Event::End { name, .. } => {
                stack.pop();
                match local(name) {
                    "case" => in_case = in_case.saturating_sub(1),
                    _ if in_case > 0 => {}
                    "script" => t.scripts.extend(script.take().map(|s| xml::unescape(&s))),
                    "t" => in_t = in_t.saturating_sub(1),
                    "p" => t.texts.push(texts.pop().unwrap_or_default()),
                    _ => {}
                }
            }
            Event::Start { name, span, empty } => {
                let name = local(name);
                if name == "case" || in_case > 0 {
                    if !empty {
                        stack.push(name);
                        in_case += (name == "case") as usize;
                    }
                    continue;
                }
                let parent = stack.iter().rev().find(|n| !matches!(**n, "switch" | "default")).copied();
                if name == "tbl" {
                    let n = |a| attr(src, &span, a).filter(|v| v.bytes().all(|b| b.is_ascii_digit())).unwrap_or("?".into());
                    t.tables.push(format!("{}x{}", n("rowCnt"), n("colCnt")));
                }
                if name == "script" && parent == Some("equation") {
                    if empty {
                        t.scripts.push(String::new());
                    } else {
                        script = Some(String::new());
                    }
                }
                if name == "p" {
                    t.add("paragraphs");
                } else if let Some(k) = element_kind(name) {
                    t.add(k);
                }
                let known = match parent {
                    Some("run") => RUN_CHILDREN.contains(&name) || matches!(name, "video" | "chart"),
                    Some("ctrl") => CTRL_CHILDREN.contains(&name),
                    _ => true,
                };
                if !known && !matches!(name, "switch" | "default") {
                    t.add("unknownControls");
                }
                if in_t > 0
                    && let Some(p) = texts.last_mut()
                {
                    match name {
                        "tab" => p.push('\t'),
                        "lineBreak" | "columnBreak" => p.push('\n'),
                        "hyphen" => p.push('\u{ad}'),
                        "nbSpace" => p.push('\u{a0}'),
                        "fwSpace" => p.push('\u{2007}'),
                        _ => {}
                    }
                }
                if empty {
                    if name == "p" {
                        t.texts.push(String::new());
                    }
                    continue;
                }
                stack.push(name);
                match name {
                    "p" => texts.push(String::new()),
                    "t" => in_t += 1,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Difference {
    /// Which count it is about (`raw.tables`).
    pub metric: String,
    pub message_ko: String,
    /// Something of the document itself was lost or changed.
    pub content: bool,
}

/// What is not the same in `b`.
pub fn compare(a: &Inventory, b: &Inventory) -> Vec<Difference> {
    let mut out = Vec::new();
    let mut put = |metric: &str, message_ko: String, content| out.push(Difference { metric: format!("raw.{metric}"), message_ko, content });
    for (k, ko) in KINDS {
        let (x, y) = (a.kinds[k], b.kinds[k]);
        if x != y {
            put(k, format!("{ko}: {x}개 → {y}개"), true);
        }
    }
    if a.non_editable != b.non_editable {
        put("nonEditable", format!("고칠 수 없는 개체: {}개 → {}개", a.non_editable, b.non_editable), true);
    }
    if a.fonts != b.fonts {
        let gone: Vec<&str> = a.fonts.iter().filter(|f| !b.fonts.contains(f)).map(String::as_str).collect();
        let new: Vec<&str> = b.fonts.iter().filter(|f| !a.fonts.contains(f)).map(String::as_str).collect();
        put("fonts", format!("글꼴: 사라짐 [{}], 생김 [{}]", gone.join(", "), new.join(", ")), true);
    }
    if a.text_chars != b.text_chars {
        put("textChars", format!("글자 수: {} → {}", a.text_chars, b.text_chars), true);
    }
    if a.text_sha256 != b.text_sha256 {
        put("textSha256", "글이 다릅니다".into(), true);
    }
    if a.equation_script_sha256 != b.equation_script_sha256 {
        put("equationScripts", "수식의 내용이 다릅니다".into(), true);
    }
    if a.table_shape_sha256 != b.table_shape_sha256 {
        put("tableShapes", "표의 줄 수나 칸 수가 다릅니다".into(), true);
    }
    if a.bin_data_count != b.bin_data_count {
        put("binDataCount", format!("들어 있는 그림이나 파일: {}개 → {}개", a.bin_data_count, b.bin_data_count), true);
    }
    if a.bin_data_sha256 != b.bin_data_sha256 {
        put("binDataSha256", "들어 있는 그림이나 파일의 내용이 다릅니다".into(), true);
    }
    if a.orphan_bin_data != b.orphan_bin_data {
        put("orphanBinData", "쓰이지 않는 그림의 수가 다릅니다".into(), false);
    }
    out
}
