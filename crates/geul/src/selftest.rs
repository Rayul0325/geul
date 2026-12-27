//! `geul selftest sweep|edit|census|inventory FILES…`: tries on documents of your own, one line for
//! each file. Nothing is written to disk.
//!   edit       every kind of change, one at a time, saved in memory and read back
//!   census     what only opening and saving would lose
//!   sweep      fills every blank (`--spots`: every place of the map), checks, takes it back, spoils it
//!   inventory  what is in the file
use geul_core::blank::{self, Blank, BlankKind, Part, Target};
use geul_core::doc::Doc;
use geul_core::edit::Edit;
use geul_core::{check, edit, fill, record, sha256_hex};
use std::path::Path;
use std::process::ExitCode;

pub fn run(words: &[&str]) -> ExitCode {
    if let ["inventory", files @ ..] = words {
        for f in files {
            let line = match std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| geul_core::inventory::of(&b).map_err(|e| e.to_string())) {
                Ok(i) => serde_json::to_string(&i).expect("JSON"),
                Err(e) => serde_json::json!({"error": e}).to_string(),
            };
            println!("{line}");
        }
        return ExitCode::SUCCESS;
    }
    if let ["sweep", files @ ..] = words {
        // Any documents: fill all that may be filled, check, take back, spoil. One line per file.
        // `--spots`: every place of the map instead of the finder's blanks.
        let (every, files) = if let ["--spots", rest @ ..] = files { (true, rest) } else { (false, files) };
        for f in files {
            let line = match std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| Ok((geul_core::read(&b).map_err(|e| format!("못 읽음 {e}"))?, b))) {
                Ok((doc, b)) => match fill_and_spoil(&b, &doc, &if every { blank::spots(&doc) } else { blank::find(&doc) }) {
                    Ok(n) => format!("좋음 {n}"),
                    Err(e) => format!("나쁨 {e}"),
                },
                Err(e) => e,
            };
            println!("{f}\t{}", line.replace('\n', " "));
        }
        return ExitCode::SUCCESS;
    }
    if let ["census", files @ ..] = words {
        // What only opening and saving loses.
        for f in files {
            let one = || -> Result<String, String> {
                let b = std::fs::read(f).map_err(|e| e.to_string())?;
                let was = geul_edit::census::of(&b)?;
                let now = geul_edit::census::of(&geul_edit::Session::open(&b)?.plain(if b.starts_with(b"PK") { geul_edit::Kind::Hwpx } else { geul_edit::Kind::Hwp }, None)?)?;
                Ok(geul_edit::census::losses(&was, &now).iter().map(|(k, a, b)| format!("{k} {a}→{b}")).collect::<Vec<_>>().join(" ; "))
            };
            println!("{f}\t{}", one().unwrap_or_else(|e| format!("오류 {e}")).replace('\n', " "));
        }
        return ExitCode::SUCCESS;
    }
    if let ["edit", files @ ..] = words {
        // Any documents: one change at a time, saved and read back. One line per file and change.
        for f in files {
            for (what, line) in changes(Path::new(f)) {
                println!("{f}\t{what}\t{}", line.replace(['\n', '\t'], " "));
            }
        }
        return ExitCode::SUCCESS;
    }
    eprintln!("geul selftest edit|census|sweep [--spots]|inventory <파일…>");
    ExitCode::from(2)
}

/// Every kind of change on a document that was not made for it.
fn changes(file: &Path) -> Vec<(String, String)> {
    use geul_edit::{Kind, Op, Session};
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => return vec![("open".into(), format!("못 읽음 {e}"))],
    };
    match geul_core::read(&bytes) {
        Ok(d) if d.locked.is_none() => {}
        Ok(d) => return vec![("open".into(), format!("잠김 {}", d.locked.unwrap_or_default()))],
        Err(e) => return vec![("open".into(), format!("못 읽음 {e}"))],
    }
    let kind = if bytes.starts_with(b"PK") { Kind::Hwpx } else { Kind::Hwp };
    let lines = match Session::open(&bytes) {
        Ok(s) => geul_edit::outline(s.document()),
        Err(e) => return vec![("open".into(), format!("못 엶 {e}"))],
    };
    // A paragraph with words in the middle, and a table with room to work in.
    let plain: Vec<&str> = lines.iter().filter(|l| l.starts_with('p') && l.contains(" | ") && !l.contains('[')).filter_map(|l| l.split(' ').next()).collect();
    let (some, far) = (plain.get(plain.len() / 2), plain.last());
    let table = lines.iter().map(|l| l.trim()).filter(|l| l.starts_with('t')).find_map(|l| {
        let mut w = l.split(' ');
        let (t, r, c) = (w.next()?, w.nth(1)?, w.next()?);
        let n = |s: &str| s.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u16>().ok();
        (n(r)? > 1 && n(c)? > 1).then_some(t)
    });
    let mut all: Vec<(&str, serde_json::Value)> = vec![("그대로 저장", serde_json::json!([])), ("끝에 문단 넣기", serde_json::json!([{"do": "insert", "text": "geul이 넣은 문단\n둘째 문단", "look": {"bold": true, "font": "맑은 고딕"}}]))];
    if let (Some(p), Some(q)) = (some, far) {
        all.push(("문단 바꾸기", serde_json::json!([{"do": "set_text", "at": p, "text": "새로 쓴 글 가나다"}])));
        all.push(("문단 모양", serde_json::json!([{"do": "look", "at": p, "look": {"size": 14, "color": "#aa0000", "align": "center", "line_spacing": 200, "keep_next": true}}])));
        all.push(("문단 앞에 넣기", serde_json::json!([{"do": "insert", "after": p, "text": "사이에 넣은 글"}])));
        all.push(("문단 지우기", serde_json::json!([{"do": "delete", "at": p}])));
        all.push(("표 만들기", serde_json::json!([{"do": "table", "after": p, "rows": [["가", "나"], ["다", "라"]], "header": true}])));
        if p != q {
            all.push(("문단 옮기기", serde_json::json!([{"do": "move", "at": p, "after": q}])));
            all.push(("문단 앞으로", serde_json::json!([{"do": "move", "at": q, "after": p}])));
        }
    }
    if let Some(t) = table {
        all.push(("줄 넣기", serde_json::json!([{"do": "insert_rows", "at": t, "after": 1, "rows": [["새 줄"]]}])));
        all.push(("칸 넣기", serde_json::json!([{"do": "insert_cols", "at": t, "after": 1, "cols": [["새 칸"]]}])));
        all.push(("줄 지우기", serde_json::json!([{"do": "delete_rows", "at": t, "from": 2}])));
        all.push(("칸 합치기", serde_json::json!([{"do": "merge", "from": format!("{t}r1c1"), "to": format!("{t}r2c1")}])));
        all.push(("칸 나누기", serde_json::json!([{"do": "split", "at": format!("{t}r1c1"), "cols": 2}])));
        all.push(("칸 글", serde_json::json!([{"do": "set_text", "at": format!("{t}r1c1"), "text": "칸의 새 글\n둘째 줄"}])));
        all.push(("칸 바탕색", serde_json::json!([{"do": "look", "at": format!("{t}r1c1"), "look": {"fill": "#d9e2f3", "bold": true}}])));
        all.push(("표 지우기", serde_json::json!([{"do": "delete_table", "at": t}])));
    }
    all.into_iter()
        .map(|(what, steps)| {
            let ops: Vec<Op> = serde_json::from_value(steps).expect("steps");
            let one = || -> Result<(), String> {
                let mut s = Session::open(&bytes)?;
                s.run(&ops, &|_| Err("없음".into())).map_err(|e| format!("거절 {e}"))?;
                s.save(kind).map(|_| ()).map_err(|e| format!("저장 안 함 {e}"))
            };
            let line = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(one)) {
                Ok(Ok(())) => "좋음".to_string(),
                Ok(Err(e)) => e,
                Err(_) => "엔진이 멈춤".to_string(),
            };
            (what.to_string(), line)
        })
        .collect()
}


fn fill_and_spoil(bytes: &[u8], doc: &Doc, blanks: &[Blank]) -> Result<usize, String> {
    let answers: Vec<fill::Answer> = blanks
        .iter()
        .filter(|b| b.sure && b.refused.is_none())
        .enumerate()
        .map(|(n, b)| fill::Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: some_value(n, b) })
        .collect();
    if answers.is_empty() {
        return Ok(0);
    }
    let say = |e: geul_core::Error| e.to_string();
    let plan = fill::plan(doc, blanks, &sha256_hex(bytes), &answers, &[]).map_err(say)?;
    let copy = edit::apply(bytes, doc, &plan.edits).map_err(say)?;
    let blank = |id: &str| blanks.iter().find(|b| b.id == id).expect("asked for");
    let asked: Vec<check::Asked> = answers.iter().map(|a| check::Asked { blank: blank(&a.id), value: &a.value }).collect();
    check::require(bytes, &copy, &plan.edits, &asked).map_err(say)?;
    take_back(bytes, doc, &plan, &copy)?;
    let caught = |what: &str, spoiled: &[u8], edits: &[Edit], asked: &[check::Asked]| match check::unexpected(bytes, spoiled, edits, asked) {
        Ok(v) if v.is_empty() => Err(format!("{what}: 검사가 놓쳤습니다")),
        _ => Ok(()),
    };
    caught("아무것도 안 채운 사본", bytes, &plan.edits, &[])?;
    for n in 0..plan.edits.len().min(40) {
        let mut fewer = plan.edits.clone();
        fewer.remove(n);
        caught("부탁하지 않은 칸 하나", &copy, &fewer, &[])?;
        let mut other = plan.edits.clone();
        other[n].text.push('.');
        caught("글자 하나 다름", &copy, &other, &[])?;
    }
    for n in 0..asked.len().min(40) {
        let wrong = match asked[n].blank.kind {
            BlankKind::Box => continue,
            BlankKind::Date => {
                let part = |i: usize| asked[n].value.split('-').nth(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(1);
                format!("{}-{}-{}", part(0) + 1, part(1) % 12 + 1, part(2) % 28 + 1)
            }
            _ => some_value(n + 1, asked[n].blank) + "9",
        };
        caught("부탁한 값과 다름", &copy, &plan.edits, &[check::Asked { blank: asked[n].blank, value: &wrong }])?;
    }
    Ok(answers.len())
}

/// The record brings every filled place back to what it was.
fn take_back(bytes: &[u8], doc: &Doc, plan: &fill::Plan, copy: &[u8]) -> Result<(), String> {
    let say = |e: geul_core::Error| e.to_string();
    let file = |b: &[u8]| record::File { name: String::new(), sha256: sha256_hex(b) };
    let request = record::Request {
        id: "r1".into(),
        at: String::new(),
        by: record::By { kind: "cli".into(), name: "selftest".into() },
        feature: "blank.fill".into(),
        from: file(bytes),
        to: file(copy),
        changes: record::changes(doc, &geul_core::read(copy).map_err(say)?, plan, &|_| String::new()).map_err(say)?,
        edits: vec![],
    };
    let record = record::Record { format: record::FORMAT.into(), requests: vec![request] };
    let undone = record::undo(copy, &record, &|_| true).map_err(say)?;
    let back = geul_core::read(&undone.bytes).map_err(say)?;
    let same = back.paras.iter().zip(&doc.paras).all(|(a, b)| a.items.iter().map(|i| (&i.kind, i.shape)).eq(b.items.iter().map(|i| (&i.kind, i.shape))));
    let fields = back.fields.iter().zip(&doc.fields).all(|(a, b)| a.touched == b.touched);
    // Printed letters in several shapes that gave way to a value stay as they are (docs/기록.md).
    let split = (1..plan.owner.len()).any(|i| plan.owner[i] == plan.owner[i - 1] && plan.edits[i].text.is_empty());
    let words = plan.edits.iter().any(|e| !e.text.is_empty() && !blank::empties(&doc.paras[e.para].items[e.range.clone()].iter().filter_map(geul_core::doc::Item::ch).collect::<String>()));
    if (undone.kept.is_empty() || split || words) && (same || split || words) && fields { Ok(()) } else { Err(format!("되돌리기가 원본과 다릅니다 (남은 것 {})", undone.kept.len())) }
}

fn some_value(n: usize, b: &Blank) -> String {
    match (&b.target, b.kind) {
        (Target::Date { parts, .. }, _) => {
            let printed = |p: Part, other: u32| parts.iter().find(|x| x.part == p && x.gap.is_none()).and_then(|x| x.printed).unwrap_or(other);
            let year = match printed(Part::Year, 2026) {
                y if y < 100 => 2000 + y,
                y => y,
            };
            let century = parts.iter().find(|x| x.part == Part::Year && x.gap.is_some()).and_then(|x| x.printed);
            let year = century.map_or(year, |c| c * 100 + 26);
            format!("{year}-{:02}-{:02}", printed(Part::Month, 1 + n as u32 % 12), printed(Part::Day, 1 + n as u32 % 28))
        }
        (Target::Digits { boxes, .. }, _) => (0..boxes.len()).map(|i| char::from(b'0' + ((i + n) % 10) as u8)).collect(),
        (_, BlankKind::Box) => "선택".into(),
        (_, BlankKind::Cell) if n % 3 == 0 => format!("값{n} <&> \"끝\"\n둘째 줄"),
        _ => format!("값{n} <&>"),
    }
}
