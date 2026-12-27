//! Small files made to hurt: they must be refused or handled quickly, never crash.
use geul_core::{blank, edit, fill, read, sha256_hex};
use std::time::{Duration, Instant};

const FORM: &[u8] = include_bytes!("../../../testdata/forms/made-1.hwpx");

fn change(part: &str, f: impl Fn(String) -> String) -> Vec<u8> {
    let zip = geul_core::zip::Archive::open(FORM).unwrap();
    let old = String::from_utf8(zip.read(zip.find(part).unwrap(), &mut Default::default()).unwrap()).unwrap();
    let new = f(old.clone());
    zip.rewrite(&[(part.to_string(), new.into_bytes())]).unwrap()
}

/// Read, find and fill everything; true when the file opened.
fn survive(what: &str, bytes: &[u8]) -> bool {
    let start = Instant::now();
    let opened = match read(bytes) {
        Err(_) => false,
        Ok(d) => {
            let blanks = blank::find(&d);
            let sha = sha256_hex(bytes);
            for b in blanks.iter().filter(|b| b.refused.is_none()).take(40) {
                let a = fill::Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: "2026-12-25".into() };
                if let Ok(p) = fill::plan(&d, &blanks, &sha, &[a], &[b.id.clone()]) {
                    let _ = edit::apply(bytes, &d, &p.edits);
                }
            }
            true
        }
    };
    assert!(start.elapsed() < Duration::from_secs(20), "{what} took {:?}", start.elapsed());
    opened
}

const S: &str = "Contents/section0.xml";

fn first_table(xml: &str, attribute: &str, value: &str) -> String {
    let at = xml.find("<hp:tbl").unwrap();
    let from = at + xml[at..].find(&format!(" {attribute}=\"")).unwrap() + attribute.len() + 3;
    let to = from + xml[from..].find('"').unwrap();
    format!("{}{value}{}", &xml[..from], &xml[to..])
}

#[test]
fn numbers_that_lie() {
    for size in ["0", "1", "4294967295", "-5", "99999999999999999999"] {
        survive("letter size", &change("Contents/header.xml", |x| x.replace("height=\"1000\"", &format!("height=\"{size}\""))));
    }
    for (name, value) in [("rowCnt", "4294967295"), ("colCnt", "4294967295"), ("rowCnt", "0"), ("colCnt", "0"), ("rowCnt", "60000")] {
        survive(name, &change(S, |x| first_table(&x, name, value)));
    }
    for name in ["rowAddr", "colAddr", "rowSpan", "colSpan", "width", "height"] {
        for value in ["4294967295", "0", "70000"] {
            survive(name, &change(S, |x| first_table(&x, name, value)));
        }
    }
    // all at once: a huge table whose cells all cover all of it
    survive("spans", &change(S, |x| {
        let x = first_table(&first_table(&x, "rowCnt", "2000"), "colCnt", "2000");
        x.replace("rowSpan=\"1\"", "rowSpan=\"2000\"").replace("colSpan=\"1\"", "colSpan=\"2000\"")
    }));
}

#[test]
fn very_long_lines() {
    for piece in ["(   ) ", "이름:     ", "□ ", "    년  월  일 ", "____ ", "(인) ", "20  .  .  . ", "년", "가     ", "(☏    ) ", "[ ] ", "□□□-"] {
        let line = piece.repeat(300_000 / piece.len());
        survive(piece, &change(S, |x| x.replace("1. 개념 정리", &line)));
    }
    // many short lines, each looking around
    let line = |t: &str| format!("<hp:p id=\"0\" paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\"><hp:t>{t}</hp:t></hp:run></hp:p>");
    for t in ["□ 가", "      ", "이름:", "____"] {
        let many = line(t).repeat(30_000);
        survive(t, &change(S, |x| x.replace("</hs:sec>", &format!("{many}</hs:sec>"))));
    }
}

#[test]
fn deep_tables() {
    let open = "<hp:p><hp:run><hp:tbl rowCnt=\"1\" colCnt=\"1\"><hp:tr><hp:tc><hp:subList>";
    let close = "</hp:subList><hp:cellAddr colAddr=\"0\" rowAddr=\"0\"/><hp:cellSpan colSpan=\"1\" rowSpan=\"1\"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p>";
    for depth in [50, 5000] {
        let opened = survive("depth", &change(S, |x| x.replace("</hs:sec>", &format!("{}{}</hs:sec>", open.repeat(depth), close.repeat(depth)))));
        assert_eq!(opened, depth == 50);
    }
}

/// One packed piece under many names would unpack without end.
#[test]
fn overlapping_pieces() {
    let end = FORM.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
    let start = u32::from_le_bytes(FORM[end + 16..end + 20].try_into().unwrap()) as usize;
    let next = start + 4 + FORM[start + 4..].windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let next = next + 4 + FORM[next + 4..].windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let second = start + 4 + FORM[start + 4..].windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let mut bad = FORM.to_vec();
    // the second directory entry points into the first piece
    let first_offset: [u8; 4] = FORM[start + 42..start + 46].try_into().unwrap();
    bad[second + 42..second + 46].copy_from_slice(&first_offset);
    assert!(next > second);
    assert!(!survive("overlap", &bad));
}

/// The compound file's directory says a stream is far longer than the file.
#[test]
fn compound_file_that_lies_about_sizes() {
    let hwp: &[u8] = include_bytes!("../../../testdata/forms/made-1.hwp");
    let name: Vec<u8> = "Section0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = hwp.windows(name.len()).position(|w| w == name).unwrap();
    for size in [u32::MAX, 1 << 30, 0] {
        let mut bad = hwp.to_vec();
        bad[at + 120..at + 124].copy_from_slice(&size.to_le_bytes());
        survive("stream size", &bad);
    }
}
