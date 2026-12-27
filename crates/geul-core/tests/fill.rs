use geul_core::blank::{self, Blank, BlankKind};
use geul_core::check::Asked;
use geul_core::edit::{self, Edit};
use geul_core::fill::{self, Answer};
use geul_core::{Code, Doc, check, read, sha256_hex};

const FORMS: [(&str, &[u8]); 4] = [
    ("made-1.hwpx", include_bytes!("../../../testdata/forms/made-1.hwpx")),
    ("made-2.hwpx", include_bytes!("../../../testdata/forms/made-2.hwpx")),
    ("made-1.hwp", include_bytes!("../../../testdata/forms/made-1.hwp")),
    ("made-2.hwp", include_bytes!("../../../testdata/forms/made-2.hwp")),
];

fn open(bytes: &[u8]) -> (Doc, Vec<Blank>) {
    let d = read(bytes).unwrap();
    let b = blank::find(&d);
    (d, b)
}
fn pick<'a>(b: &'a [Blank], label: &str) -> &'a Blank {
    b.iter().find(|b| b.label == label).unwrap_or_else(|| panic!("no blank {label}: {:?}", b.iter().map(|b| &b.label).collect::<Vec<_>>()))
}
fn answer(b: &Blank, value: &str) -> Answer {
    Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: value.into() }
}
fn fill_all(bytes: &[u8], answers: &[Answer]) -> geul_core::Result<(Vec<u8>, Vec<Edit>)> {
    let (d, b) = open(bytes);
    let plan = fill::plan(&d, &b, &sha256_hex(bytes), answers, &[])?;
    let copy = edit::apply(bytes, &d, &plan.edits)?;
    let asked: Vec<Asked> = answers.iter().map(|a| Asked { blank: b.iter().find(|b| b.id == a.id).unwrap(), value: &a.value }).collect();
    check::require(bytes, &copy, &plan.edits, &asked)?;
    Ok((copy, plan.edits))
}
fn all_text(bytes: &[u8]) -> String {
    let d = read(bytes).unwrap();
    d.paras.iter().map(|p| p.text() + "\n").collect()
}

#[test]
fn both_formats_show_the_same_blanks() {
    for n in [0, 1] {
        let (x, y) = (open(FORMS[n].1).1, open(FORMS[n + 2].1).1);
        let short = |v: &[Blank]| v.iter().map(|b| (b.kind, b.label.clone(), b.sure, b.cell.clone())).collect::<Vec<_>>();
        assert_eq!(short(&x), short(&y), "{}", FORMS[n].0);
        assert!(x.len() > 20);
    }
}

#[test]
fn every_kind_is_written_as_people_write_it() {
    for (name, bytes) in [FORMS[1], FORMS[3]] {
        let (_, b) = open(bytes);
        let dates: Vec<&Blank> = b.iter().filter(|b| b.kind == BlankKind::Date).collect();
        let (copy, _) = fill_all(
            bytes,
            &[
                answer(pick(&b, "이름"), "김 <가상> & \"둘\""),
                answer(pick(&b, "책 제목"), "어린 왕자"),
                answer(dates[0], "2026-03-05"),
                answer(dates[1], "2026년 12월 25일"),
                answer(pick(&b, "과학"), "선택"),
                answer(b.iter().find(|b| b.kind == BlankKind::Inline && b.after.starts_with(")쪽")).unwrap(), "17"),
            ],
        )
        .unwrap();
        let t = all_text(&copy);
        for want in ["김 <가상> & \"둘\"", "어린 왕자", "☑ 과학", "2026년 3월 5일", "2026년 12월 25일"] {
            assert!(blank::squeeze(&t).contains(want), "{name}: {want}\n{t}");
        }
        assert!(blank::squeeze(&t).contains("( 17 )쪽"), "{name}");
        let after = open(&copy).1;
        assert_eq!(after.len(), b.len() - 6, "{name}: filled blanks are gone from the list");
    }
}

#[test]
fn cells_take_several_lines_and_lines_do_not() {
    for (name, bytes) in FORMS {
        let (_, b) = open(bytes);
        let cell = b.iter().find(|b| b.kind == BlankKind::Cell && b.sure).unwrap();
        let (copy, _) = fill_all(bytes, &[answer(cell, "첫 줄\n둘째 줄")]).unwrap();
        assert!(all_text(&copy).contains("첫 줄\n둘째 줄"), "{name}");
        let line = b.iter().find(|b| b.kind == BlankKind::Inline && b.sure).unwrap();
        assert_eq!(fill_all(bytes, &[answer(line, "가\n나")]).unwrap_err().code, Code::BadParams, "{name}");
    }
}

#[test]
fn refusals() {
    let bytes = FORMS[1].1;
    let (d, b) = open(bytes);
    let sha = sha256_hex(bytes);
    let name = pick(&b, "이름");
    let code = |sha: &str, a: &[Answer], ok: &[String]| fill::plan(&d, &b, sha, a, ok).map(|p| p.edits.len()).map_err(|e| e.code);
    assert_eq!(code("0", &[answer(name, "가")], &[]), Err(Code::Conflict), "another file");
    assert_eq!(code(&sha, &[Answer { label: "학번".into(), ..answer(name, "가") }], &[]), Err(Code::Conflict), "another blank");
    assert_eq!(code(&sha, &[Answer { id: "b999".into(), ..answer(name, "가") }], &[]), Err(Code::NotFound));
    assert_eq!(code(&sha, &[answer(name, "가"), answer(name, "나")], &[]), Err(Code::BadParams), "twice");
    assert_eq!(code(&sha, &[answer(name, "  ")], &[]), Err(Code::BadParams), "nothing to write");
    assert_eq!(code(&sha, &[], &[]), Err(Code::BadParams));
    let unsure = b.iter().find(|b| !b.sure && b.refused.is_none()).unwrap();
    assert_eq!(code(&sha, &[answer(unsure, "가")], &[]), Err(Code::BadParams), "unsure without a person's word");
    assert_eq!(code(&sha, &[answer(unsure, "가")], &[unsure.id.clone()]), Ok(1));
    let sign = b.iter().find(|b| b.refused.is_some()).unwrap();
    assert_eq!(code(&sha, &[answer(sign, "가")], &[sign.id.clone()]), Err(Code::Unsupported), "a signature");
    let date = b.iter().find(|b| b.kind == BlankKind::Date).unwrap();
    for v in ["2026-02-29", "2026-13-01", "내일", "26-1-1", "2026-12-25 오후"] {
        assert_eq!(code(&sha, &[answer(date, v)], &[]), Err(Code::BadParams), "{v}");
    }
    assert_eq!(code(&sha, &[answer(pick(&b, "과학"), "아니오")], &[]), Err(Code::BadParams));
    // one bad value stops the good ones too
    assert_eq!(code(&sha, &[answer(name, "가"), answer(date, "내일")], &[]), Err(Code::BadParams));
    // control characters never reach the file
    let bad = Edit { para: 0, range: 0..0, text: "가\u{1}".into(), field: None };
    assert_eq!(edit::apply(bytes, &d, &[bad]).unwrap_err().code, Code::BadParams);
}

/// Changes nobody asked for, made directly in the package.
#[test]
fn the_check_sees_every_other_change() {
    use geul_core::zip::Archive;
    let bytes = FORMS[0].1;
    let (_, b) = open(bytes);
    let (copy, edits) = fill_all(bytes, &[answer(b.iter().find(|b| b.kind == BlankKind::Cell).unwrap(), "값")]).unwrap();
    assert_eq!(check::unexpected(bytes, &copy, &edits, &[]).unwrap(), Vec::<String>::new());
    let zip = Archive::open(&copy).unwrap();
    let text = |n: &str| String::from_utf8(zip.read(zip.find(n).unwrap(), &mut Default::default()).unwrap()).unwrap();
    let (section, header) = (text("Contents/section0.xml"), text("Contents/header.xml"));
    let spoil = |name: &str, from: &str, to: &str| {
        let src = if name.contains("header") { &header } else { &section };
        assert!(src.contains(from), "{from}");
        zip.rewrite(&[(name.to_string(), src.replacen(from, to, 1).into_bytes())]).unwrap()
    };
    let s = "Contents/section0.xml";
    for (what, bad) in [
        ("a cell's height", spoil(s, "<hp:cellSz width=\"", "<hp:cellSz width=\"1")),
        ("another word", spoil(s, "개념 정리", "개념 정돈")),
        ("character shape", spoil(s, "charPrIDRef=\"", "charPrIDRef=\"1")),
        ("a font", spoil("Contents/header.xml", "face=\"", "face=\"x")),
        ("a cell border", spoil(s, "borderFillIDRef=\"", "borderFillIDRef=\"1")),
    ] {
        assert!(!check::unexpected(bytes, &bad, &edits, &[]).unwrap().is_empty(), "{what} went unnoticed");
    }
    assert!(!check::unexpected(bytes, bytes, &edits, &[]).unwrap().is_empty(), "nothing was filled");
}

#[test]
fn hwp_check_sees_other_records() {
    use geul_core::hwp::{self, Container};
    let bytes = FORMS[2].1;
    let (_, b) = open(bytes);
    let (copy, edits) = fill_all(bytes, &[answer(b.iter().find(|b| b.kind == BlankKind::Cell).unwrap(), "값")]).unwrap();
    let c = Container::open(&copy).unwrap();
    let stream = c.unpack("/BodyText/Section0", &mut Default::default()).unwrap();
    let recs = hwp::records(&stream).unwrap();
    // Flip one bit in every 7th record, one at a time.
    let mut tried = 0;
    for r in recs.iter().filter(|r| !r.data.is_empty()).step_by(7) {
        let mut s = stream.clone();
        s[r.data.start + r.data.len() / 2] ^= 1;
        let mut f = cfb::CompoundFile::open(std::io::Cursor::new(copy.clone())).unwrap();
        let packed = if c.compressed { geul_core::inflate::deflate(&s) } else { s };
        std::io::Write::write_all(&mut f.create_stream("/BodyText/Section0").unwrap(), &packed).unwrap();
        let bad = f.into_inner().into_inner();
        assert!(!check::unexpected(bytes, &bad, &edits, &[]).is_ok_and(|v| v.is_empty()), "record tag {} at {:?}", r.tag, r.data);
        tried += 1;
    }
    assert!(tried > 30, "{tried}");
}

/// Everything a caller can do with a file that opens: find, plan, write, check.
fn use_it(bytes: &[u8], d: &Doc) {
    let blanks = blank::find(d);
    let sha = sha256_hex(bytes);
    for b in blanks.iter().filter(|b| b.refused.is_none()) {
        let value = match b.kind {
            BlankKind::Date => "2026-12-25",
            BlankKind::Box => "선택",
            _ => "가나 12",
        };
        if let Ok(plan) = fill::plan(d, &blanks, &sha, &[answer(b, value)], &[b.id.clone()])
            && let Ok(copy) = edit::apply(bytes, d, &plan.edits)
        {
            let _ = check::unexpected(bytes, &copy, &plan.edits, &[Asked { blank: b, value }]);
        }
    }
}

/// Broken files give an error, not a crash, and a broken file is never "filled".
#[test]
fn damaged_files_never_panic() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for (_, bytes) in FORMS {
        for _ in 0..150 {
            let mut b = bytes.to_vec();
            match next() % 3 {
                0 => b.truncate(next() % b.len()),
                _ => {
                    for _ in 0..1 + next() % 8 {
                        let i = next() % b.len();
                        b[i] = next() as u8;
                    }
                }
            }
            if let Ok(d) = read(&b) {
                use_it(&b, &d);
            }
            let _ = geul_core::inventory::of(&b);
        }
    }
}

/// Damage inside the text of the package, past the checksums.
#[test]
fn damaged_xml_and_records_never_panic() {
    use geul_core::zip::Archive;
    let zip = Archive::open(FORMS[1].1).unwrap();
    let name = "Contents/section0.xml";
    let src = zip.read(zip.find(name).unwrap(), &mut Default::default()).unwrap();
    let mut seed = 7usize;
    for _ in 0..200 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let (at, len) = ((seed >> 20) % src.len(), (seed >> 8) % 60);
        let mut s = src.clone();
        s.drain(at..(at + len).min(src.len()));
        let file = zip.rewrite(&[(name.to_string(), s)]).unwrap();
        if let Ok(d) = read(&file) {
            use_it(&file, &d);
        }
    }
}

fn section(bytes: &[u8]) -> String {
    use geul_core::zip::Archive;
    let zip = Archive::open(bytes).unwrap();
    String::from_utf8(zip.read(zip.find("Contents/section0.xml").unwrap(), &mut Default::default()).unwrap()).unwrap()
}
fn with_section(bytes: &[u8], xml: String) -> Vec<u8> {
    geul_core::zip::Archive::open(bytes).unwrap().rewrite(&[("Contents/section0.xml".into(), xml.into_bytes())]).unwrap()
}
/// made-1 with other words in place of "1. 개념 정리".
fn with_line(words: &str) -> Vec<u8> {
    let xml = section(FORMS[0].1);
    assert_eq!(xml.matches("1. 개념 정리").count(), 1);
    with_section(FORMS[0].1, xml.replace("1. 개념 정리", words))
}

/// `19  년` never becomes 1926 when 2026 was asked, `26년` never 2626, and what a form has
/// printed is never contradicted.
#[test]
fn a_printed_century_must_match() {
    for (line, value, want) in [
        ("제출일: 19  년    월    일", "2026-03-05", None),
        ("제출일: 19  년    월    일", "1998-03-05", Some("1998년 3월 5일")),
        ("제출일: 20  년    월    일", "2026-03-05", Some("2026년 3월 5일")),
        ("제출일: 20년    월    일", "2026-03-05", Some("2026년 3월 5일")),
        ("제출일: 26년    월    일", "2026-03-05", Some("26년 3월 5일")),
        ("제출일: 26년    월    일", "2025-03-05", None),
        ("제출일: 2026년    월    일", "2026-03-05", Some("2026년 3월 5일")),
        ("제출일: 2026년    월    일", "2025-03-05", None),
        ("제출일: 2026년 3월    일", "2026-03-05", Some("2026년 3월 5일")),
        ("제출일: 2026년 3월    일", "2026-04-05", None),
        ("제출일: 20  .    .    .", "2026-03-05", Some("2026. 3. 5.")),
        ("제출일: 19  .    .    .", "2026-03-05", None),
        ("제출일:      년    월    일", "2026-03-05", Some("2026년 3월 5일")),
    ] {
        let bytes = with_line(line);
        let (_, b) = open(&bytes);
        let date = b.iter().find(|b| b.kind == BlankKind::Date && b.label == "제출일").unwrap_or_else(|| panic!("no date in {line}"));
        match (fill_all(&bytes, &[answer(date, value)]), want) {
            (Ok((copy, _)), Some(w)) => assert!(blank::squeeze(&all_text(&copy)).contains(w), "{line} + {value}: {}", blank::squeeze(&all_text(&copy))),
            (Err(e), None) => assert_eq!(e.code, Code::BadParams, "{line} + {value}"),
            (Ok(_), None) => panic!("{line} took {value}"),
            (Err(e), Some(_)) => panic!("{line} + {value}: {e}"),
        }
    }
}

/// The value is read back from the copy, not taken from the edits.
#[test]
fn the_check_compares_with_what_was_asked() {
    for (_, bytes) in FORMS {
        let (d, b) = open(bytes);
        for kind in [BlankKind::Cell, BlankKind::Inline, BlankKind::Date] {
            let Some(blank) = b.iter().find(|x| x.kind == kind && x.sure) else { continue };
            let (good, bad) = if kind == BlankKind::Date { ("2026-03-05", "2026-03-06") } else { ("가상", "가정") };
            let plan = fill::plan(&d, &b, &sha256_hex(bytes), &[answer(blank, good)], &[]).unwrap();
            let copy = edit::apply(bytes, &d, &plan.edits).unwrap();
            assert_eq!(check::unexpected(bytes, &copy, &plan.edits, &[Asked { blank, value: good }]).unwrap(), Vec::<String>::new());
            assert!(!check::unexpected(bytes, &copy, &plan.edits, &[Asked { blank, value: bad }]).unwrap().is_empty(), "{kind:?}");
        }
    }
}

/// Tabs, marker pens and tags inside the changed paragraph itself.
#[test]
fn the_check_sees_losses_inside_the_changed_paragraph() {
    let xml = section(FORMS[0].1);
    let at = xml.find("학년").unwrap() + "학년".len();
    let mark = r##"<hp:markpenBegin color="#FFFF00"/><hp:tab width="4000" leader="3" type="1"/><hp:markpenEnd/>"##;
    let bytes = with_section(FORMS[0].1, format!("{}{mark}{}", &xml[..at], &xml[at..]));
    let (d, b) = open(&bytes);
    let para = d.paras.iter().position(|p| p.text().contains("학년\t")).unwrap();
    let blank = b.iter().find(|b| b.at.0 == para && b.refused.is_none()).unwrap();
    let (copy, edits) = fill_all(&bytes, &[answer(blank, "2")]).unwrap();
    let after = section(&copy);
    assert!(after.contains(mark));
    for (from, to) in [
        ("width=\"4000\" leader", "width=\"4001\" leader"),
        ("leader=\"3\"", "leader=\"0\""),
        ("#FFFF00", "#00FF00"),
        ("<hp:markpenEnd/>", ""),
    ] {
        assert_eq!(after.matches(from).count(), 1, "{from}");
        let bad = with_section(&copy, after.replace(from, to));
        assert!(!check::unexpected(&bytes, &bad, &edits, &[]).unwrap().is_empty(), "{from} → {to:?} went unnoticed");
    }
}

/// Dates and flags of the packed files, and the seal behind an HWP section.
#[test]
fn the_check_sees_the_container() {
    let bytes = FORMS[0].1;
    let (_, b) = open(bytes);
    let (copy, edits) = fill_all(bytes, &[answer(b.iter().find(|b| b.kind == BlankKind::Cell).unwrap(), "값")]).unwrap();
    let directory = copy.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for (what, offset) in [("made by", 4), ("time", 12), ("date", 14), ("attributes", 38)] {
        let mut bad = copy.clone();
        bad[directory + offset] ^= 1;
        assert!(!check::unexpected(bytes, &bad, &edits, &[]).is_ok_and(|v| v.is_empty()), "{what}");
    }
    use geul_core::hwp::Container;
    use geul_core::inflate::seal;
    use std::io::Write;
    let bytes = FORMS[2].1;
    let path = "/BodyText/Section0";
    let write = |file: &[u8], data: &[u8]| {
        let mut f = cfb::CompoundFile::open(std::io::Cursor::new(file.to_vec())).unwrap();
        f.create_stream(path).unwrap().write_all(data).unwrap();
        f.into_inner().into_inner()
    };
    let (raw, plain) = {
        let c = Container::open(bytes).unwrap();
        (c.get(path).unwrap().to_vec(), c.unpack(path, &mut Default::default()).unwrap())
    };
    let used = raw.len() - Container::open(bytes).unwrap().trailer(path, &mut Default::default()).unwrap().len();
    let sealed = write(bytes, &[&raw[..used], &seal(&plain)].concat());
    let (_, b) = open(&sealed);
    let (copy, edits) = fill_all(&sealed, &[answer(b.iter().find(|b| b.kind == BlankKind::Cell).unwrap(), "값")]).unwrap();
    let c = Container::open(&copy).unwrap();
    let now = c.unpack(path, &mut Default::default()).unwrap();
    assert_eq!(c.trailer(path, &mut Default::default()).unwrap(), seal(&now), "한글 finds a fresh checksum");
    let raw = c.get(path).unwrap();
    let bad = write(&copy, &raw[..raw.len() - 8]);
    assert!(!check::unexpected(&sealed, &bad, &edits, &[]).unwrap().is_empty(), "a lost checksum");
}

/// Two blanks with one name: the place must be said, and must be right.
#[test]
fn repeated_labels_need_the_place() {
    let bytes = with_line("번호:               번호:          ");
    let (d, b) = open(&bytes);
    let two: Vec<&Blank> = b.iter().filter(|b| b.label == "번호").collect();
    assert_eq!(two.len(), 2, "{b:?}");
    assert_ne!(two[0].place, two[1].place);
    let code = |a: Answer| fill::plan(&d, &b, &sha256_hex(&bytes), &[a], &[two[1].id.clone()]).map(|_| ()).map_err(|e| e.code);
    assert_eq!(code(answer(two[1], "7")), Ok(()));
    assert_eq!(code(Answer { place: None, ..answer(two[1], "7") }), Err(Code::BadParams));
    assert_eq!(code(Answer { place: Some(two[0].place.clone()), ..answer(two[1], "7") }), Err(Code::Conflict));
}

/// Some files keep a header inside the section's setup: it is not part of the body.
#[test]
fn a_header_in_the_section_setup_is_not_body() {
    let xml = section(FORMS[0].1);
    let header = r#"<hp:header id="9"><hp:subList><hp:p id="0" paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>머리말 이름:          </hp:t></hp:run></hp:p></hp:subList></hp:header></hp:secPr>"#;
    let bytes = with_section(FORMS[0].1, xml.replacen("</hp:secPr>", header, 1));
    let (_, b) = open(&bytes);
    let blank = b.iter().find(|b| b.label.contains("머리말")).unwrap();
    assert!(blank.refused.as_deref().is_some_and(|r| r.contains("구역 설정")), "{blank:?}");
}

/// Numbers beside a date that are part of it for a reader: another spelling, or cut off by a mark
/// (`|` = the end of a marker pen's stroke). Never two years side by side, never a wrong day.
#[test]
fn a_number_beside_the_date_is_not_overlooked() {
    let gaps = "년    월    일";
    let lines: Vec<String> = ["(2025)", "２０２５", "②⓪②⑤", "2025\u{200b}", "[2025] ", "2025\u{feff}  ", "2025|", "20|25", "2025.  ", "2025-", "2025*", "2025:", "2025》", "이천이십오  ", "二〇二五  ", "(20) "]
        .iter()
        .map(|f| format!("{f}{gaps}"))
        .chain(["2026년    월 1|   일", "2026년 1|   월   일", "2025|/    /    /    ", "2025|.    .    .    .", "２０２５.    .    .    .", "2026년    월 ３   일"].map(String::from))
        .collect();
    for line in lines {
        let bytes = with_line(&format!("제출일: {}", line.replace('|', "<hp:markpenEnd/>")));
        let (d, b) = open(&bytes);
        let para = d.paras.iter().position(|p| p.text().contains("제출일:")).unwrap();
        for x in b.iter().filter(|x| x.at.0 == para && x.kind == BlankKind::Date) {
            assert!(x.refused.is_some() && !x.sure, "{line}: {x:?}");
        }
    }
    for line in ["1.    년    월    일", "(1)      년    월    일", "1)      년    월    일", "①     년    월    일", "[별지 2]         년    월    일", "제3호 서식      년    월    일"] {
        let bytes = with_line(line);
        let (d, b) = open(&bytes);
        let para = d.paras.iter().position(|p| blank::squeeze(&p.text()) == blank::squeeze(line)).unwrap();
        let x = b.iter().find(|x| x.at.0 == para && x.kind == BlankKind::Date).unwrap();
        fill_all(&bytes, &[Answer { value: "2026-03-05".into(), ..answer(x, "") }]).unwrap_or_else(|e| panic!("{line}: {e} {x:?}"));
    }
}

/// Letters that only show what belongs there, and numbers that mean what they say.
#[test]
fn stand_ins_and_real_numbers() {
    let all = |s: &str| {
        let ch: Vec<char> = s.chars().collect();
        blank::stand_ins(&ch).into_iter().map(|r| ch[r].iter().collect::<String>()).collect::<Vec<_>>()
    };
    for (line, want) in [
        ("0,000,000원(월단가)×0명×8월=00,000,000원", vec!["0,000,000", "0", "00,000,000"]),
        ("또는 0,000,000원×12월×1.1", vec!["0,000,000"]),
        ("(20××)", vec!["20××"]),
        ("위탁(20××.×∼20××.××)", vec!["20××.×∼20××.××"]),
        ("제목 (20××. ×. ~ 20××. ×.)", vec!["20××"]),
        ("ㅇㅇㅇ(이하", vec!["ㅇㅇㅇ"]),
        ("○○고등학교 ○ 항목", vec!["○○"]),
        ("1,000,000원 2,500원 100% 2020년 2000년 3.00 0.01 10:00 007 제0호", vec![]),
        ("가로×세로 5×7 2×3×4", vec![]),
        ("010-0000-1234", vec![]),
    ] {
        let got = all(line);
        if line.starts_with("제목") {
            assert!(!got.is_empty(), "{line}: {got:?}");
        } else {
            assert_eq!(got, want, "{line}");
        }
    }
}

/// The value takes the room of the stand-in, in both spellings of the file, and undo brings it back.
#[test]
fn a_value_replaces_its_stand_in() {
    let bytes = with_line("예산: 000,000원 (20××)  시간   :   ~   :   ");
    let d = read(&bytes).unwrap();
    let spots = blank::spots(&d);
    let para = d.paras.iter().position(|p| p.text().contains("예산")).unwrap();
    let here: Vec<&Blank> = spots.iter().filter(|b| b.at.0 == para && matches!(b.why.as_str(), "견본" | "시각")).collect();
    assert_eq!(here.iter().map(|b| b.why.as_str()).collect::<Vec<_>>(), ["견본", "견본", "시각"], "{here:?}");
    let answers: Vec<Answer> = here.iter().zip(["12,000", "2026", "10:30"]).map(|(b, v)| answer(b, v)).collect();
    let ids: Vec<String> = here.iter().map(|b| b.id.clone()).collect();
    let plan = fill::plan(&d, &spots, &sha256_hex(&bytes), &answers, &ids).unwrap();
    let copy = edit::apply(&bytes, &d, &plan.edits).unwrap();
    let asked: Vec<Asked> = here.iter().zip(&answers).map(|(b, a)| Asked { blank: b, value: &a.value }).collect();
    check::require(&bytes, &copy, &plan.edits, &asked).unwrap();
    let line = blank::squeeze(&read(&copy).unwrap().paras[para].text());
    assert!(line.starts_with("예산: 12,000원 (2026)") && line.contains("10:30") && !line.contains("000,000"), "{line}");
}

/// Brackets that end in a word for a stamp are stamp places on the map; names of offices are not.
#[test]
fn stamp_words_and_offices() {
    for (words, stamp) in [("(인 또는 서명)", true), ("(사업자 직인)", true), ("(수행 주관부서명)", false), ("(기관명)", false), ("(확인)", false)] {
        let d = read(&with_line(&format!("홍길동 {words}"))).unwrap();
        let para = d.paras.iter().position(|p| p.text().contains("홍길동")).unwrap();
        let found = blank::spots(&d).iter().any(|b| b.at.0 == para && matches!(b.target, blank::Target::Sign));
        assert_eq!(found, stamp, "{words}");
    }
}
