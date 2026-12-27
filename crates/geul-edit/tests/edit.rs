//! Real jobs on documents made here, read back by geul's own reader and not by the engine.
use geul_edit::{Image, Kind, Op, Session, outline};
use serde_json::{Value, json};

fn ops(v: Value) -> Vec<Op> {
    serde_json::from_value(v).unwrap()
}
fn no_picture(_: &str) -> Result<Image, String> {
    Err("no picture here".into())
}
/// A PNG of one colour, the smallest that says its size.
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    b.extend([8, 2, 0, 0, 0, 1, 2, 3, 4]);
    b.extend(b"\0\0\0\0IEND\xae\x42\x60\x82");
    b
}
fn make(kind: Kind, steps: Value) -> Vec<u8> {
    let mut s = Session::blank().unwrap();
    s.run(&ops(steps), &|_| Image::read(png(400, 200))).unwrap();
    s.save(kind).unwrap()
}
fn edit(bytes: &[u8], kind: Kind, steps: Value) -> Result<Vec<u8>, String> {
    let mut s = Session::open(bytes)?;
    s.run(&serde_json::from_value::<Vec<Op>>(steps).map_err(|e| e.to_string())?, &no_picture)?;
    s.save(kind)
}
/// Body paragraphs with words, then the tables, as geul reads them.
fn read(bytes: &[u8]) -> (Vec<String>, Vec<Vec<String>>) {
    let d = geul_core::read(bytes).unwrap();
    let body = d.paras.iter().filter(|p| matches!(p.home, geul_core::doc::Home::Body)).map(|p| p.text().trim().to_string()).filter(|t| !t.is_empty()).collect();
    let tables = (0..d.tables.len()).map(|t| (0..d.tables[t].cells.len()).map(|c| d.cell_text(t, c).trim().to_string()).collect()).collect();
    (body, tables)
}
const KINDS: [Kind; 2] = [Kind::Hwp, Kind::Hwpx];

fn sample(kind: Kind) -> Vec<u8> {
    make(kind, json!([
        {"do": "insert", "text": "제목", "look": {"bold": true, "size": 20, "align": "center"}},
        {"do": "insert", "text": "첫째 문단\n둘째 문단\n셋째 문단"},
        {"do": "table", "rows": [["가", "나", "다"], ["1", "2", "3"], ["4", "5", "6"]], "header": true},
        {"do": "insert", "text": "표 뒤 문단"},
        {"do": "picture", "file": "x.png", "width_mm": 60},
        {"do": "insert", "text": "끝"}
    ]))
}

#[test]
fn a_new_document_holds_what_was_asked_for() {
    for kind in KINDS {
        let (body, tables) = read(&sample(kind));
        assert_eq!(body, ["제목", "첫째 문단", "둘째 문단", "셋째 문단", "표 뒤 문단", "끝"], "{kind:?}");
        assert_eq!(tables, [["가", "나", "다", "1", "2", "3", "4", "5", "6"]]);
        let s = Session::open(&sample(kind)).unwrap();
        let lines = outline(s.document());
        assert!(lines[0].contains("p1 | 제목") && lines[0].contains("20pt") && lines[0].contains("굵게") && lines[0].contains("가운데"), "{lines:?}");
        // The next paragraph does not take the title's look.
        assert!(lines[1].contains("10pt") && !lines[1].contains("굵게"), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("[그림 60×30mm]")), "{lines:?}");
    }
}

#[test]
fn numbers_stay_while_things_move() {
    for kind in KINDS {
        let was = sample(kind);
        // p1 title, p2-p4, p5 table, p6 behind it, p7 picture, p8 end
        let now = edit(&was, kind, json!([
            {"do": "insert", "before": "p2", "text": "맨 앞에 넣음"},
            {"do": "delete", "at": "p3"},
            {"do": "set_text", "at": "p4", "text": "셋째를 고침"},
            {"do": "move", "at": "p8", "after": "p1"},
            {"do": "insert_rows", "at": "t1", "after": 1, "rows": [["새", "줄", "!"]]},
            {"do": "set_text", "at": "t1r2c2", "text": "둘"},
            {"do": "delete_rows", "at": "t1", "from": 3},
            {"do": "delete_cols", "at": "t1", "from": 1},
            {"do": "set_text", "at": "t1r2c3", "text": "셋\n넷"}
        ])).unwrap();
        let (body, tables) = read(&now);
        assert_eq!(body, ["제목", "끝", "맨 앞에 넣음", "첫째 문단", "셋째를 고침", "표 뒤 문단"], "{kind:?}");
        assert_eq!(tables, [["나", "다", "줄", "!", "둘", "셋\n넷"]], "{kind:?}");
    }
}

#[test]
fn cells_are_merged_split_and_coloured() {
    for kind in KINDS {
        let was = sample(kind);
        let now = edit(&was, kind, json!([
            {"do": "merge", "from": "t1r2c1", "to": "t1r3c1", "text": "합친 칸"},
            {"do": "split", "at": "t1r1c3", "cols": 2},
            {"do": "look", "at": ["t1r1c1", "t1r1c2"], "look": {"fill": "#d9e2f3", "bold": true, "align": "center"}}
        ])).unwrap();
        let s = Session::open(&now).unwrap();
        let lines = outline(s.document()).join("\n");
        assert!(lines.contains("t1 표 3줄 4칸") && lines.contains("c1(합침, r3c1까지) 합친 칸"), "{lines}");
        let again = edit(&now, kind, json!([{"do": "split", "at": "t1r2c1"}])).unwrap();
        assert_eq!(read(&again).1[0].iter().filter(|c| *c == "합친 칸").count(), 1);
    }
}

#[test]
fn columns_are_as_wide_as_asked() {
    for kind in KINDS {
        let was = make(kind, json!([{"do": "table", "rows": [["가", "나", "다"], ["1", "2", "3"]], "widths": [1, 2, 1]}]));
        let width = |b: &[u8]| {
            let s = Session::open(b).unwrap();
            let rhwp::model::control::Control::Table(t) = s.document().sections[0].paragraphs[0].controls.last().unwrap() else { panic!() };
            t.cells.iter().map(|c| c.width).collect::<Vec<_>>()
        };
        let w = width(&was);
        assert!(w[1].abs_diff(2 * w[0]) < 10 && w[0] == w[2] && w[..3] == w[3..], "{w:?}");
        let now = edit(&was, kind, json!([{"do": "col_widths", "at": "t1", "widths": [2, 1, 1]}, {"do": "insert_cols", "at": "t1", "after": 3, "cols": [["새", "4"]], "look": {"fill": "#eeeeee"}}])).unwrap();
        let w = width(&now);
        assert!(w[0].abs_diff(2 * w[1]) < 20, "{w:?}");
        assert!(outline(Session::open(&now).unwrap().document()).join("\n").contains("c4 새 ⟨바탕 #eeeeee"));
        assert!(edit(&was, kind, json!([{"do": "col_widths", "at": "t1", "widths": [1, 1]}])).unwrap_err().contains("칸 3개"));
    }
}

#[test]
fn a_part_of_a_line_is_changed() {
    for kind in KINDS {
        let was = make(kind, json!([{"do": "insert", "text": "온도는 10도, 압력은 1기압, 온도는 20도"}, {"do": "table", "rows": [["온도", "값"]]}]));
        let now = edit(&was, kind, json!([{"do": "replace", "find": "온도", "with": "기온", "times": 3}, {"do": "look", "at": "p1", "text": "1기압", "look": {"color": "#aa0000", "font": "맑은 고딕"}}])).unwrap();
        let (body, tables) = read(&now);
        assert_eq!((body[0].as_str(), tables[0][0].as_str()), ("기온는 10도, 압력은 1기압, 기온는 20도", "기온"));
        let lines = outline(Session::open(&now).unwrap().document());
        assert!(lines[0].contains("모양이 중간에 바뀜"), "{lines:?}");
    }
}

/// What used to be "done" without being done, or took more along than was said.
#[test]
fn nothing_fails_in_silence() {
    for kind in KINDS {
        let was = sample(kind);
        for (steps, words) in [
            (json!([{"do": "look", "at": "p1", "look": {"fontFamily": "맑은 고딕"}}]), "unknown field"),
            (json!([{"do": "paint", "at": "p1"}]), "unknown variant"),
            (json!([{"do": "insert", "text": "x", "where": "p1"}]), "unknown field"),
            (json!([{"do": "look", "at": "p1", "look": {}}]), "바꿀 자리와 모양"),
            (json!([{"do": "look", "at": "p1", "look": {"color": "red"}}]), "색은"),
            (json!([{"do": "look", "at": "p1", "look": {"fill": "#ffffff"}}]), "표의 칸에만"),
            (json!([{"do": "delete", "at": "p5"}]), "p5에는 표가 들어 있어 함께 지워집니다"),
            (json!([{"do": "delete", "at": "p4", "to": "p8"}]), "표가 들어"),
            (json!([{"do": "delete", "at": "p1"}]), "첫 문단"),
            (json!([{"do": "set_text", "at": "p7", "text": "x"}]), "그림이 들어"),
            (json!([{"do": "set_text", "at": "p99", "text": "x"}]), "자리가 없습니다"),
            (json!([{"do": "set_text", "at": "t1r9c1", "text": "x"}]), "9번째 줄이 없습니다"),
            (json!([{"do": "set_text", "at": "t2r1c1", "text": "x"}]), "자리가 없습니다"),
            (json!([{"do": "replace", "find": "없는 글", "with": "x"}]), "찾지 못했습니다"),
            (json!([{"do": "replace", "find": "문단", "with": "x", "times": 1}]), "4번 나옵니다"),
            (json!([{"do": "look", "at": "p2", "text": "넷째", "look": {"bold": true}}]), "찾지 못했습니다"),
            (json!([{"do": "delete", "at": "p3"}, {"do": "set_text", "at": "p3", "text": "x"}]), "2번째 일: 앞의 단계에서 이미 지운"),
            (json!([{"do": "delete_table", "at": "t1"}, {"do": "set_text", "at": "t1r1c1", "text": "x"}]), "이미 지운 표"),
            (json!([{"do": "delete_rows", "at": "t1", "from": 1, "to": 3}]), "통째로 사라집니다"),
            (json!([{"do": "merge", "from": "t1r1c1", "to": "t1r2c2", "text": "x"}, {"do": "set_text", "at": "t1r2c2", "text": "y"}]), "합쳐진 자리"),
            (json!([{"do": "move", "at": "p2", "to": "p4", "after": "p3"}]), "자신의 옆"),
            (json!([{"do": "insert", "text": "a\u{7}b"}]), "넣을 수 없는 글자"),
            (json!([{"do": "picture", "file": "x.png"}]), "no picture here"),
            (json!([{"do": "table", "rows": [["a", "b"], ["c"]]}]), "같은 수의 칸"),
        ] {
            let e = edit(&was, kind, steps.clone()).expect_err(&steps.to_string());
            assert!(e.contains(words), "{steps}: {e}");
        }
        // Said out loud, it is done.
        let (_, tables) = read(&edit(&was, kind, json!([{"do": "delete", "at": "p5", "with_objects": true}])).unwrap());
        assert!(tables.is_empty());
    }
}

/// Hundreds of random lists of changes, held against a plain list of lines.
#[test]
fn random_changes_do_what_a_list_of_lines_does() {
    let mut seed: u64 = std::env::var("GEUL_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
    let runs: usize = std::env::var("GEUL_RUNS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut roll = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for run in 0..runs {
        let kind = KINDS[run % 2];
        let lines: Vec<String> = (1..=8).map(|i| format!("줄{i} {}", "가나다라 ".repeat(1 + i * 3))).collect();
        let was = make(kind, json!([{"do": "insert", "text": lines.join("\n")}]));
        // (number or name, words)
        let mut model: Vec<(String, String)> = lines.iter().enumerate().map(|(i, l)| (format!("p{}", i + 1), l.trim().to_string())).collect();
        let mut steps = Vec::new();
        for n in 0..1 + roll(8) {
            let at = roll(model.len());
            let place = model[at].0.clone();
            match roll(5) {
                0 => {
                    let (name, text) = (format!("새{n}"), format!("넣은 줄 {n}"));
                    steps.push(json!({"do": "insert", "after": place, "text": text, "as": name}));
                    model.insert(at + 1, (name, text));
                }
                1 => {
                    let text = format!("바꾼 줄 {n}");
                    steps.push(json!({"do": "set_text", "at": place, "text": text}));
                    model[at].1 = text;
                }
                2 if at > 0 => {
                    steps.push(json!({"do": "delete", "at": place}));
                    model.remove(at);
                }
                3 if at > 0 => {
                    let to = roll(model.len());
                    if to != at {
                        steps.push(json!({"do": "move", "at": place, "after": model[to].0}));
                        let one = model.remove(at);
                        model.insert(if to > at { to } else { to + 1 }, one);
                    }
                }
                _ => steps.push(json!({"do": "look", "at": place, "look": {"size": 8 + roll(10), "bold": roll(2) == 0, "align": "right"}})),
            }
        }
        let now = edit(&was, kind, json!(steps)).unwrap_or_else(|e| panic!("run {run}: {e}\n{steps:?}"));
        let want: Vec<String> = model.into_iter().map(|m| m.1).collect();
        assert_eq!(read(&now).0, want, "run {run}: {steps:?}");
    }
}

/// Every case here did harm once, or said that it was done when it was not.
#[test]
fn nothing_is_lost_or_only_said() {
    use rhwp::model::control::Control;
    fn grid(b: &[u8], f: impl Fn(&rhwp::model::table::Table) -> Vec<u32>) -> Vec<u32> {
        let s = Session::open(b).unwrap();
        let p = &s.document().sections[0].paragraphs;
        p.iter().flat_map(|p| &p.controls).find_map(|c| if let Control::Table(t) = c { Some(f(t)) } else { None }).unwrap()
    }
    let width = |b: &[u8]| grid(b, |t| vec![t.common.width])[0];
    let rows = json!([["가", "나", "다"], ["1", "2", "3"], ["4", "5", "6"]]);
    for kind in KINDS {
        let was = make(kind, json!([{"do": "insert", "text": "앞"}, {"do": "table", "rows": rows}, {"do": "insert", "text": "뒤"}]));
        let w = width(&was);
        // The width stays when rows come and go, and when columns come; it shrinks with a column.
        for steps in [json!([{"do": "delete_rows", "at": "t1", "from": 2}]), json!([{"do": "insert_rows", "at": "t1", "after": 1, "rows": [["a"]]}]), json!([{"do": "split", "at": "t1r2c2", "rows": 2}])] {
            assert_eq!(width(&edit(&was, kind, steps).unwrap()), w);
        }
        assert!(width(&edit(&was, kind, json!([{"do": "insert_cols", "at": "t1", "after": 3, "cols": [["a"]]}])).unwrap()).abs_diff(w) < 20);
        assert!(width(&edit(&was, kind, json!([{"do": "delete_cols", "at": "t1", "from": 1}])).unwrap()).abs_diff(w * 2 / 3) < 20);
        // A column that was split goes as a whole, and "behind it" is behind both halves.
        let cells = |b: &[u8]| read(b).1[0].clone();
        let now = edit(&was, kind, json!([{"do": "split", "at": "t1r2c2", "cols": 2}, {"do": "delete_cols", "at": "t1", "from": 2}])).unwrap();
        assert_eq!(cells(&now), ["가", "다", "1", "3", "4", "6"]);
        let now = edit(&was, kind, json!([{"do": "split", "at": "t1r2c2", "cols": 2}, {"do": "insert_cols", "at": "t1", "after": 2, "cols": [["새"]]}])).unwrap();
        assert_eq!(cells(&now)[..4], ["가", "나", "새", "다"]);
        // An empty cell and an empty line take a look too.
        let made = make(kind, json!([{"do": "insert", "text": "글\n\n끝"}, {"do": "table", "rows": [["", "x"]]}]));
        let now = edit(&made, kind, json!([{"do": "look", "at": ["p2", "t1r1c1"], "look": {"bold": true, "size": 20}}])).unwrap();
        let lines = outline(Session::open(&now).unwrap().document()).join("\n");
        assert!(lines.contains("p2 (빈 문단)  ⟨양쪽, 줄 간격 160%, 함초롬바탕 20pt, 굵게⟩") && lines.contains("20pt 굵게"), "{lines}");
        // Words that are gone are gone from the preview.
        let now = edit(&made, kind, json!([{"do": "set_text", "at": "p1", "text": "가림"}])).unwrap();
        if let Some(p) = &Session::open(&now).unwrap().document().preview {
            assert!(p.text.as_ref().is_none_or(|t| t.starts_with("가림")), "{:?}", p.text);
        }
        // A table first, and a merged cell that goes entirely, without a wrong note.
        make(kind, json!([{"do": "table", "rows": [["가"]]}]));
        let mut s = Session::open(&was).unwrap();
        s.run(&ops(json!([{"do": "merge", "from": "t1r1c1", "to": "t1r2c1", "text": "합계"}, {"do": "delete_rows", "at": "t1", "from": 1, "to": 2}])), &no_picture).unwrap();
        assert!(s.notes.is_empty(), "{:?}", s.notes);
    }
    let mut cut = png(10, 10);
    cut.truncate(33);
    assert!(Image::read(cut).err().unwrap().contains("끝까지"));
}

/// And what the next look at it found.
#[test]
fn previews_columns_and_wrong_refusals() {
    use rhwp::model::control::Control;
    // Removed words live on nowhere in the package.
    let was = make(Kind::Hwpx, json!([{"do": "insert", "text": "비밀스러운낱말 하나"}, {"do": "insert", "text": "둘"}]));
    let parts = |b: &[u8]| {
        let zip = geul_core::zip::Archive::open(b).unwrap();
        let mut budget = geul_core::inflate::Budget::default();
        zip.order().iter().filter(|n| !n.ends_with('/')).map(|n| (n.to_string(), zip.read(zip.find(n).unwrap(), &mut budget).unwrap())).collect::<Vec<_>>()
    };
    let now = edit(&was, Kind::Hwpx, json!([{"do": "set_text", "at": "p1", "text": "가림"}])).unwrap();
    for (name, data) in parts(&now) {
        assert!(!String::from_utf8_lossy(&data).contains("비밀스러운낱말"), "{name}");
    }
    // A column goes from a table with merged cells: every row is as wide as the table.
    for kind in KINDS {
        let was = make(kind, json!([{"do": "table", "rows": [["1", "2", "3", "4"], ["5", "6", "7", "8"], ["9", "a", "b", "c"]], "widths": [1, 3, 2, 4]}, {"do": "merge", "from": "t1r1c1", "to": "t1r1c2"}, {"do": "merge", "from": "t1r2c2", "to": "t1r2c4"}]));
        for col in 1..=4 {
            let now = edit(&was, kind, json!([{"do": "delete_cols", "at": "t1", "from": col}])).unwrap();
            let s = Session::open(&now).unwrap();
            let p = &s.document().sections[0].paragraphs;
            let t = p.iter().flat_map(|p| &p.controls).find_map(|c| if let Control::Table(t) = c { Some(t) } else { None }).unwrap();
            for r in 0..t.row_count {
                let row: u32 = t.cells.iter().filter(|c| c.row == r).map(|c| c.width).sum();
                assert!(row.abs_diff(t.common.width) < 20, "column {col}, row {r}: {row} in {}", t.common.width);
            }
        }
    }
}

/// The empty document of the engine carries a name, a date and a path of whoever made it.
#[test]
fn a_new_document_names_nobody() {
    let mut s = Session::blank().unwrap();
    s.run(&[serde_json::from_value(serde_json::json!({"do": "insert", "text": "가"})).unwrap()], &|_| Err(String::new())).unwrap();
    let copy = Session::open(&s.save(Kind::Hwp).unwrap()).unwrap();
    let streams = &copy.document().extra_streams;
    let get = |end: &str| &streams.iter().find(|(n, _)| n.ends_with(end)).unwrap().1;
    assert!(get("_LinkDoc").iter().all(|b| *b == 0));
    // Two times and the number of pages are the only values; every text is empty.
    let set = get("HwpSummaryInformation");
    let at = |i: usize| u32::from_le_bytes(set[i..i + 4].try_into().unwrap()) as usize;
    let mut texts = 0;
    for k in 0..at(52) {
        let value = 48 + at(60 + 8 * k);
        if at(value) == 0x1f {
            texts += 1;
            assert_eq!((at(value + 4), at(value + 8)), (1, 0));
        }
    }
    assert_eq!((at(52), texts), (10, 7));
}
