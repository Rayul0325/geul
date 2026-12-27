//! What is in a file, counted from its bytes and not through the engine: what the engine does not
//! know it leaves out when it reads, and then nobody misses it. The original is held against the
//! same document only opened and saved: if that alone loses something, nothing is changed here.
use geul_core::hwp::{self, Container, tag};
use geul_core::inflate::Budget;
use geul_core::zip::Archive;
use std::collections::BTreeMap;

pub type Census = BTreeMap<String, i64>;

/// Bookkeeping that every program writes in its own way, or that is computed anew.
const LAYOUT: [&str; 11] = ["linesegarray", "lineseg", "run", "t", "p", "ctrl", "switch", "case", "default", "heading", "label"];

pub fn of(bytes: &[u8]) -> Result<Census, String> {
    if bytes.starts_with(b"PK") { hwpx(bytes) } else { hwp(bytes) }
}

fn hwp(bytes: &[u8]) -> Result<Census, String> {
    let e = |e: geul_core::Error| e.to_string();
    let file = Container::open(bytes).map_err(e)?;
    let mut budget = Budget::default();
    let mut out = Census::new();
    let mut add = |k: String, n: i64| *out.entry(k).or_default() += n;
    let mut paths = file.section_paths();
    paths.push("/DocInfo".into());
    for path in paths {
        let info = path.contains("DocInfo");
        let stream = file.unpack(&path, &mut budget).map_err(e)?;
        for r in hwp::records(&stream).map_err(e)? {
            let data = &stream[r.data.clone()];
            match r.tag {
                tag::PARA_LINE_SEG | tag::PARA_CHAR_SHAPE => {}
                tag::PARA_TEXT => {
                    let units = hwp::u16s(data);
                    let (mut i, mut letters) = (0, 0);
                    while i < units.len() {
                        let wide = units[i] < 32 && !hwp::is_single(units[i]);
                        letters += (units[i] >= 32) as i64;
                        i += if wide { 8 } else { 1 };
                    }
                    add("글자".into(), letters);
                }
                tag::CTRL_HEADER => add(format!("개체 {}", hwp::four_cc(data)), 1),
                t if info => add(format!("정보 {t}"), 1),
                t => add(format!("기록 {t}"), 1),
            }
        }
    }
    Ok(out)
}

fn hwpx(bytes: &[u8]) -> Result<Census, String> {
    let zip = Archive::open(bytes).map_err(|e| e.to_string())?;
    let mut budget = Budget::default();
    let mut out = Census::new();
    let mut add = |k: String, n: i64| *out.entry(k).or_default() += n;
    for name in zip.order() {
        if name.starts_with("BinData/") && !name.ends_with('/') {
            add("붙은 파일".into(), 1);
        }
        if !name.starts_with("Contents/") || !name.ends_with(".xml") {
            continue;
        }
        let raw = zip.read(zip.find(name).expect("listed"), &mut budget).map_err(|e| e.to_string())?;
        let text = String::from_utf8(raw).map_err(|_| format!("{name}이 UTF-8이 아닙니다"))?;
        // Also says whether it is XML at all, with every prefix declared.
        let options = roxmltree::ParsingOptions { nodes_limit: 20_000_000, ..Default::default() };
        let mut numbers = std::collections::HashSet::new();
        let tree = roxmltree::Document::parse_with_options(&text, options).map_err(|e| format!("{name}이 올바른 XML이 아닙니다: {e}"))?;
        for node in tree.descendants() {
            if node.is_text() && node.ancestors().any(|a| a.tag_name().name() == "t") {
                add("글자".into(), node.text().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).count() as i64);
            }
            if !node.is_element() {
                continue;
            }
            let kind = node.tag_name().name();
            // How the file would run as a slide show; and what says "none" and may as well be left out.
            let none = |n: &str| node.attribute(n).is_some_and(|v| v.eq_ignore_ascii_case("none"));
            if node.ancestors().any(|a| a.tag_name().name() == "presentation") || kind == "shadow" && none("type") || kind == "winBrush" && none("faceColor") {
                continue;
            }
            // Empty lists, empty fills, lines that are none; and one page number twice in a paragraph.
            let empty = matches!(kind, "numberings" | "bullets") && node.attribute("itemCnt") == Some("0")
                || kind == "fillBrush" && !node.children().any(|c| c.is_element())
                || matches!(kind, "diagonal" | "slash" | "backSlash") && none("type");
            let paragraph = || node.ancestors().find(|a| a.tag_name().name() == "p").map(|a| a.id());
            if empty || kind == "pageNum" && !numbers.insert((paragraph(), node.attributes().map(|a| a.value()).collect::<Vec<_>>())) {
                continue;
            }
            if !LAYOUT.contains(&kind) {
                add(kind.to_string(), 1);
            }
            for a in node.attributes().filter(|a| a.name() == "href" && !a.value().is_empty()) {
                add(format!("링크 {}", a.name()), 1);
            }
        }
    }
    Ok(out)
}

/// For a person: what kind of thing a count is about.
pub fn word(kind: &str) -> String {
    match kind {
        "기록 93" | "memo" => "메모",
        "개체 tbl " | "tbl" => "표",
        "개체 gso " | "container" | "pic" => "그림이나 도형",
        "기록 66" | "기록 72" => "바탕쪽이나 메모의 글",
        "기록 87" => "개체에 붙은 설정",
        "hyphen" | "hypen" => "붙임표",
        "링크 href" => "링크",
        "unknownObj" => "모르는 개체",
        "bookmark" => "책갈피",
        other => return other.to_string(),
    }
    .into()
}

/// What there is less of.
pub fn losses(before: &Census, after: &Census) -> Vec<(String, i64, i64)> {
    let less = |(k, n): (&String, &i64)| {
        let now = after.get(k).copied().unwrap_or(0);
        (now < *n).then(|| (k.clone(), *n, now))
    };
    before.iter().filter_map(less).collect()
}
