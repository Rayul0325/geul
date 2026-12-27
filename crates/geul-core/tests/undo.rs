//! What people do to a filled copy, and records that lie: undo must never touch a person's words.
use geul_core::blank::{self, Blank};
use geul_core::check::{self, Asked};
use geul_core::edit;
use geul_core::fill::{self, Answer};
use geul_core::record::{self, By, File, Record, Request};
use geul_core::zip::Archive;
use geul_core::{read, sha256_hex};
const FORM: &[u8] = include_bytes!("../../../testdata/forms/made-1.hwpx");
const S: &str = "Contents/section0.xml";
fn pack(body: &str) -> Vec<u8> {
    let z = Archive::open(FORM).unwrap();
    let xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\" ?><hs:sec xmlns:hs=\"http://www.hancom.co.kr/hwpml/2011/section\" xmlns:hp=\"http://www.hancom.co.kr/hwpml/2011/paragraph\">{body}</hs:sec>");
    z.rewrite(&[(S.into(), xml.into_bytes())]).unwrap()
}
fn p(s: &str) -> String { if s.is_empty() { "<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\"/></hp:p>".into() } else { format!("<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\"><hp:t>{s}</hp:t></hp:run></hp:p>") } }
fn table(rows: &[&[&str]]) -> String {
    let mut out = format!("<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\"><hp:tbl rowCnt=\"{}\" colCnt=\"{}\" borderFillIDRef=\"2\">", rows.len(), rows[0].len());
    for (r, row) in rows.iter().enumerate() {
        out += "<hp:tr>";
        for (c, t) in row.iter().enumerate() {
            let inner = if t.starts_with('<') { t.to_string() } else { p(t) };
            out += &format!("<hp:tc borderFillIDRef=\"2\"><hp:subList>{inner}</hp:subList><hp:cellAddr colAddr=\"{c}\" rowAddr=\"{r}\"/><hp:cellSpan colSpan=\"1\" rowSpan=\"1\"/><hp:cellSz width=\"9000\" height=\"3000\"/></hp:tc>");
        }
        out += "</hp:tr>";
    }
    out + "</hp:tbl></hp:run></hp:p>"
}
/// The same with one more column in front: a label merged over all rows.
fn merged(group: &str, rows: &[&[&str]]) -> String {
    let plain = table(rows);
    if group.is_empty() {
        return plain;
    }
    // Only this table's own addresses move; those of inner tables stay.
    let label = format!("<hp:tc borderFillIDRef=\"2\"><hp:subList>{}</hp:subList><hp:cellAddr colAddr=\"0\" rowAddr=\"0\"/><hp:cellSpan colSpan=\"1\" rowSpan=\"{}\"/><hp:cellSz width=\"9000\" height=\"3000\"/></hp:tc>", p(group), rows.len());
    let mut out = String::new();
    let (mut rest, mut depth) = (&plain[..], 0);
    while let Some(at) = rest.find('<') {
        let end = at + rest[at..].find('>').unwrap() + 1;
        let tag = &rest[at..end];
        out += &rest[..at];
        rest = &rest[end..];
        depth += tag.starts_with("<hp:tbl") as i32;
        if depth == 1 && tag.starts_with("<hp:tbl") {
            out += &tag.replace(&format!("colCnt=\"{}\"", rows[0].len()), &format!("colCnt=\"{}\"", rows[0].len() + 1));
        } else if depth == 1 && tag.starts_with("<hp:cellAddr") {
            let col: usize = tag.split('"').nth(1).unwrap().parse().unwrap();
            out += &tag.replacen(&format!("colAddr=\"{col}\""), &format!("colAddr=\"{}\"", col + 1), 1);
        } else {
            out += tag;
            if depth == 1 && tag == "<hp:tr>" && !out.contains(&label) {
                out += &label;
            }
        }
        depth -= (tag == "</hp:tbl>") as i32;
    }
    out + rest
}
fn request(bytes: &[u8], id: &str, want: &[(&str, &str)]) -> (Vec<u8>, Record) {
    let d = read(bytes).unwrap();
    let bl = blank::find(&d);
    let pick = |l: &str| -> &Blank { bl.iter().find(|b| b.label == l).unwrap_or_else(|| panic!("no {l} in {:?}", bl.iter().map(|b| &b.label).collect::<Vec<_>>())) };
    let ans: Vec<Answer> = want.iter().map(|(l, v)| { let b = pick(l); Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: v.to_string() } }).collect();
    let ok: Vec<String> = ans.iter().map(|a| a.id.clone()).collect();
    let plan = fill::plan(&d, &bl, &sha256_hex(bytes), &ans, &ok).unwrap();
    let copy = edit::apply(bytes, &d, &plan.edits).unwrap();
    let asked: Vec<Asked> = ans.iter().map(|a| Asked { blank: bl.iter().find(|b| b.id == a.id).unwrap(), value: &a.value }).collect();
    check::require(bytes, &copy, &plan.edits, &asked).unwrap();
    let place = |id: &str| bl.iter().find(|b| b.id == id).unwrap().place.clone();
    let r = Request { id: id.into(), at: "x".into(), by: By { kind: "mcp".into(), name: "t".into() }, feature: "blank.fill".into(), from: File { name: "a".into(), sha256: "".into() }, to: File { name: "b".into(), sha256: "".into() }, edits: vec![], changes: record::changes(&d, &read(&copy).unwrap(), &plan, &place).unwrap() };
    (copy, Record { format: record::FORMAT.into(), requests: vec![r] })
}
fn words(b: &[u8]) -> Vec<String> { read(b).unwrap().paras.iter().map(|p| p.text()).filter(|t| !t.is_empty()).collect() }
/// Undo everything in what the person left; the words that remain, and the numbers of places taken back and kept.
fn undone(person: &[u8], rec: &Record) -> (Vec<String>, usize, usize) {
    let u = record::undo(person, rec, &|_| true).unwrap();
    (words(&u.bytes), u.restored.len(), u.kept.len())
}
/// Undo must leave the document exactly as the person left it.
fn stays(what: &str, person: &[u8], rec: &Record) {
    let (left, restored, kept) = undone(person, rec);
    assert_eq!((left, restored, kept > 0), (words(person), 0, true), "{what}");
}

#[test]
fn a_moved_answer() {
    let f = pack(&table(&[&["보호자", ""], &["학생", ""]]));
    let (copy, r) = request(&f, "r1", &[("보호자", "홍길동")]);
    assert_eq!(undone(&copy, &r), (words(&f), 1, 0));
    stays("moved", &pack(&table(&[&["보호자", ""], &["학생", "홍길동"]])), &r);
    stays("corrected", &pack(&table(&[&["보호자", "김철수"], &["학생", "홍길동"]])), &r);
}

#[test]
fn b_swapped_answers() {
    let f = pack(&table(&[&["성", ""], &["이름", ""]]));
    let (_, r) = request(&f, "r1", &[("성", "길동"), ("이름", "홍")]);
    stays("swapped", &pack(&table(&[&["성", "홍"], &["이름", "길동"]])), &r);
}

#[test]
fn c_rows_added_and_removed() {
    let f = pack(&table(&[&["알레르기", ""], &["복용약", ""]]));
    let (_, r) = request(&f, "r1", &[("알레르기", "없음"), ("복용약", "없음")]);
    stays("row above", &pack(&table(&[&["지병", "없음"], &["알레르기", "없음"], &["복용약", "없음"]])), &r);
    // one row out, another in: the size is the same, the names are not
    stays("a row out, a row in", &pack(&table(&[&["지병", "없음"], &["복용약", "없음"]])), &r);
    let (_, r) = request(&f, "r1", &[("알레르기", "없음")]);
    stays("row slid up", &pack(&table(&[&["복용약", "없음"]])), &r);
}

/// A log: headings on top, no names at the left. A row is known only by all its words.
#[test]
fn d_rows_without_names() {
    let head: &[&str] = &["날짜", "내용"];
    let f = pack(&table(&[head, &["", ""], &["", ""]]));
    let d = read(&f).unwrap();
    let bl = blank::find(&d);
    assert_eq!(bl.len(), 4);
    let ans: Vec<Answer> = [(0, "3월"), (1, "없음"), (3, "없음")].iter().map(|&(i, v)| Answer { id: bl[i].id.clone(), label: bl[i].label.clone(), place: Some(bl[i].place.clone()), instead_of: None, value: v.into() }).collect();
    let ok: Vec<String> = ans.iter().map(|a| a.id.clone()).collect();
    let plan = fill::plan(&d, &bl, &sha256_hex(&f), &ans, &ok).unwrap();
    let copy = edit::apply(&f, &d, &plan.edits).unwrap();
    let file = || File { name: "a".into(), sha256: String::new() };
    let changes = record::changes(&d, &read(&copy).unwrap(), &plan, &|_| String::new()).unwrap();
    let by = By { kind: "mcp".into(), name: "t".into() };
    let r = Record { format: record::FORMAT.into(), requests: vec![Request { id: "r".into(), at: "x".into(), by, feature: "blank.fill".into(), from: file(), to: file(), changes, edits: vec![] }] };
    assert_eq!(undone(&copy, &r), (words(&f), 3, 0));
    // the person rewrote the first row: it stays whole, the second goes back
    let (left, restored, kept) = undone(&pack(&table(&[head, &["5월", "없음"], &["", "없음"]])), &r);
    assert_eq!((left, restored, kept), (vec!["날짜".into(), "내용".into(), "5월".into(), "없음".into()], 1, 2));
}

#[test]
fn e_inner_tables() {
    let form = |a: &str, b: &str| pack(&table(&[&["갑", &table(&[&["성명", a]])], &["을", &table(&[&["성명", b]])]]));
    let f = form("", "");
    let (copy, r) = request(&f, "r1", &[("성명", "홍길동")]);
    assert_eq!(undone(&copy, &r), (words(&f), 1, 0));
    stays("other inner table", &form("", "홍길동"), &r);
    // the other twin is gone; the row's name says which one is left
    let person = pack(&table(&[&["갑", &table(&[&["성명", "홍길동"]])], &["을", ""]]));
    assert_eq!(undone(&person, &r), (vec!["갑".into(), "성명".into(), "을".into()], 1, 0));
    stays("rows renamed", &pack(&table(&[&["을", &table(&[&["성명", "홍길동"]])], &["갑", &table(&[&["성명", ""]])]])), &r);
}

#[test]
fn f_body_lines() {
    let f = pack(&(p("이름:") + &p("끝")));
    let (_, r) = request(&f, "r1", &[("이름", "홍길동")]);
    stays("written again elsewhere", &pack(&(p("다른 글") + &p("끝") + &p("이름: 홍길동"))), &r);
    // a new neighbour: not surely the same line any more
    stays("title above", &pack(&(p("새 제목") + &p("이름: 홍길동") + &p("끝"))), &r);
    let head = p("서식") + &p("신청서") + &p("제목");
    let far = head.clone() + &p("이름:") + &p("끝") + &p("끝말") + &p("맺음");
    let (_, r2) = request(&pack(&far), "r1", &[("이름", "홍길동")]);
    let grown = pack(&(p("맨 위에 더함") + &head + &p("이름: 홍길동") + &p("끝") + &p("끝말") + &p("더함") + &p("맺음")));
    assert_eq!(undone(&grown, &r2).1, 1);
    // A person corrects one of the tool's lines: that one stays, its neighbours go back.
    let three = |a: &str, b: &str, c: &str| pack(&(head.clone() + &p(&format!("이름:{a}")) + &p(&format!("번호:{b}")) + &p(&format!("주소:{c}")) + &p("끝")));
    let (_, r3) = request(&three("", "", ""), "r1", &[("이름", "홍길동"), ("번호", "7"), ("주소", "서울")]);
    let (left, restored, kept) = undone(&three(" 홍길동", " 8", " 서울"), &r3);
    assert_eq!((left[3..6].to_vec(), restored, kept), (vec!["이름:".into(), "번호: 8".into(), "주소:".into()], 2, 1));
    stays("copied", &pack(&(p("이름: 홍길동") + &p("끝") + &p("이름: 홍길동") + &p("끝"))), &r);
}

#[test]
fn g_fields() {
    let fb = |id: &str, n: &str, d: &str| format!("<hp:ctrl><hp:fieldBegin id=\"{id}\" type=\"CLICK_HERE\" name=\"{n}\"{d}><hp:parameters cnt=\"1\" name=\"\"><hp:stringParam name=\"Direction\">안내</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl>");
    let fe = |id: &str| format!("<hp:ctrl><hp:fieldEnd beginIDRef=\"{id}\"/></hp:ctrl>");
    let t = |s: &str| format!("<hp:t>{s}</hp:t>");
    let para = |s: String| format!("<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\">{s}</hp:run></hp:p>");
    let f = pack(&para(fb("1", "학교", " dirty=\"1\"") + &t("가람고교") + &fe("1") + &t(" ") + &fb("2", "이름", "") + &t("안내") + &fe("2")));
    let (copy, r) = request(&f, "r1", &[("이름", "홍길동")]);
    let u = record::undo(&copy, &r, &|_| true).unwrap();
    assert_eq!(words(&u.bytes), words(&f));
    assert_eq!(read(&u.bytes).unwrap().fields.iter().map(|f| f.touched).collect::<Vec<_>>(), [true, false]);
    let person = pack(&para(fb("1", "학교", " dirty=\"1\"") + &t("가람고교") + &fe("1") + &t(" 홍길동")));
    stays("frame removed", &person, &r);
    assert!(read(&record::undo(&person, &r, &|_| true).unwrap().bytes).unwrap().fields[0].touched);
}

/// Whatever a record claims, undo puts no words into a document.
#[test]
fn h_records_that_lie() {
    let f = pack(&(table(&[&["금액", "100원"], &["이름", ""]]) + &p("위 금액을 지급한다")));
    let (copy, good) = request(&f, "r1", &[("이름 100원", "홍")]);
    let lie = |change: &dyn Fn(&mut record::Change)| {
        let mut r = good.clone();
        change(&mut r.requests[0].changes[0]);
        stays("a lie", &copy, &r);
    };
    let amount = |c: &mut record::Change| {
        c.at.steps[0].cell = 1;
        c.at.offset_after = 0;
        (c.from, c.to) = ("900".into(), "100".into());
        (c.spot_before, c.spot_after) = (sha256_hex("900원".as_bytes()), sha256_hex("100원".as_bytes()));
    };
    lie(&amount);
    lie(&|c| {
        amount(c);
        let ring = record::Ring { rows: 2, cols: 2, cells: 4, printed: vec![], names: None, row: None };
        c.near = record::Near::Cell { lines: Default::default(), tables: vec![ring], alike: record::Alike { nth: 0, of: 1, words: sha256_hex(b""), same: 1, before: None } };
    });
    lie(&|c| c.at.steps[0].cell = 77);
    lie(&|c| c.at.steps.clear());
    lie(&|c| c.at.offset_after = usize::MAX);
    lie(&|c| c.at.paragraph = usize::MAX);
    lie(&|c| c.from = "가\u{1}".into());
    lie(&|c| c.from = " ".into()); // contradicts spot_before
    lie(&|c| c.to = String::new());
    let mut twice = good.clone();
    let again = twice.requests[0].changes[0].clone();
    twice.requests[0].changes.push(again);
    stays("twice", &copy, &twice);
}

#[test]
fn i_large_tables_are_quick() {
    let rows: Vec<[String; 2]> = (0..3000).map(|i| [format!("줄{i}"), String::new()]).collect();
    let make = |rows: &[[String; 2]]| {
        let v: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        pack(&table(&v.iter().map(Vec::as_slice).collect::<Vec<_>>()))
    };
    let f = make(&rows);
    let want: Vec<(String, String)> = (0..3000).map(|i| (format!("줄{i}"), format!("값{i}"))).collect();
    let (copy, r) = request(&f, "r1", &want.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    let start = std::time::Instant::now();
    assert_eq!(undone(&copy, &r), (words(&f), 3000, 0));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

/// In both formats, forms that repeat themselves. testdata/undo-cases:
/// `<name>.form` as given, `<name>.person` as a person left it after the fill in list.tsv.
/// Columns: name, words of the person, how often they must still be there, `label|nth|value` …
#[test]
fn j_forms_that_repeat_themselves() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/undo-cases");
    let list = std::fs::read_to_string(dir.join("list.tsv")).unwrap();
    let mut seen = 0;
    for line in list.lines() {
        let c: Vec<&str> = line.split('\t').collect();
        for ext in ["hwpx", "hwp"] {
            let get = |k: &str| std::fs::read(dir.join(format!("{}.{k}.{ext}", c[0]))).unwrap();
            let (form, person) = (get("form"), get("person"));
            let d = read(&form).unwrap();
            let bl = blank::find(&d);
            let ans: Vec<Answer> = c[3..]
                .iter()
                .map(|x| {
                    let v: Vec<&str> = x.split('|').collect();
                    let b = bl.iter().filter(|b| b.label.contains(v[0])).nth(v[1].parse().unwrap()).unwrap();
                    Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: v[2].replace("\\n", "\n") }
                })
                .collect();
            let ok: Vec<String> = ans.iter().map(|a| a.id.clone()).collect();
            let plan = fill::plan(&d, &bl, &sha256_hex(&form), &ans, &ok).unwrap();
            let copy = edit::apply(&form, &d, &plan.edits).unwrap();
            let file = || File { name: "a".into(), sha256: String::new() };
            let changes = record::changes(&d, &read(&copy).unwrap(), &plan, &|_| String::new()).unwrap();
            let by = By { kind: "mcp".into(), name: "t".into() };
            let r = Record { format: record::FORMAT.into(), requests: vec![Request { id: "r".into(), at: "x".into(), by, feature: "blank.fill".into(), from: file(), to: file(), changes, edits: vec![] }] };
            assert_eq!((undone(&copy, &r).0, undone(&copy, &r).2), (words(&form), 0), "{} {ext}: a clean copy goes back", c[0]);
            let left = undone(&person, &r).0.join("\n");
            assert!(left.matches(c[1]).count() >= c[2].parse().unwrap(), "{} {ext}: lost {} in {left:?}", c[0], c[1]);
            seen += 1;
        }
    }
    assert_eq!(seen, 2 * list.lines().count());
    assert!(seen >= 60);
}

/// Three equal blocks: an answer moved from one to another is never erased.
#[test]
fn k_three_equal_blocks() {
    let block = |n: &str| p("학생") + &p(&format!("이름:{n}")) + &p("연락처:");
    let f = pack(&(block("") + &block("") + &block("")));
    let (copy, r) = request(&f, "r1", &[("이름", " 홍길동")]);
    assert_eq!(undone(&copy, &r), (words(&f), 1, 0));
    stays("moved to the second", &pack(&(block("") + &block(" 홍길동") + &block(""))), &r);
    stays("one removed, name in the next", &pack(&(block(" 홍길동") + &block(""))), &r);
    stays("another answered too", &pack(&(block(" 홍길동") + &block(" 김철수") + &block(""))), &r);
}

// ---------------------------------------------------------------- a person at random

/// A place to write in. `mine`: a person put the present words there (or emptied it).
#[derive(Clone, Debug)]
struct Slot {
    words: String,
    mine: bool,
    /// Which slot of the form this is; new ones get new numbers.
    id: usize,
}
#[derive(Clone, Debug)]
enum Part {
    Text(&'static str),
    Line(&'static str, Slot),
    /// A label merged over all rows (perhaps none), then rows of a name (perhaps empty) and slots;
    /// the last of a row may be a table of its own.
    Table(&'static str, Vec<(&'static str, Vec<Slot>, Option<Box<Part>>)>),
}
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len())]
    }
}
const HEADS: [&str; 3] = ["학생", "보호자", "학생"];
const NAMES: [&str; 3] = ["이름", "연락처", "이름"];
const WORDS: [&str; 3] = ["홍길동", "없음", "없음"];

struct Model {
    dice: Dice,
    next: usize,
}
impl Model {
    fn slot(&mut self, mine: bool) -> Slot {
        self.next += 1;
        Slot { words: String::new(), mine, id: self.next }
    }
    fn part(&mut self, mine: bool, deep: bool) -> Part {
        match self.dice.roll(if deep { 6 } else { 4 }) {
            0 if deep => Part::Text(self.dice.of(&HEADS)),
            1 | 5 if deep => Part::Line(self.dice.of(&NAMES), self.slot(mine)),
            _ => {
                let (named, wide) = (self.dice.roll(3) > 0, 1 + self.dice.roll(2));
                let inner = deep && self.dice.roll(3) == 0;
                let rows = 1 + self.dice.roll(3);
                let group = if self.dice.roll(4) == 0 { "가족" } else { "" };
                Part::Table(group, (0..rows).map(|_| self.row(mine, named, wide, inner)).collect())
            }
        }
    }
    fn row(&mut self, mine: bool, named: bool, wide: usize, inner: bool) -> (&'static str, Vec<Slot>, Option<Box<Part>>) {
        let name = if named { self.dice.of(&NAMES) } else { "" };
        let slots = (0..wide).map(|_| self.slot(mine)).collect();
        (name, slots, inner.then(|| Box::new(loop {
            if let t @ Part::Table(..) = self.part(mine, false) {
                break t;
            }
        })))
    }
}
fn render(parts: &[Part]) -> String {
    let one = |part: &Part| match part {
        Part::Text(t) => p(t),
        Part::Line(n, s) if s.words.is_empty() => p(&format!("{n}:")),
        Part::Line(n, s) => p(&format!("{n}: {}", s.words)),
        Part::Table(group, rows) => {
            let cells: Vec<Vec<String>> = rows
                .iter()
                .map(|(n, slots, inner)| {
                    let mut row = vec![n.to_string()];
                    row.extend(slots.iter().map(|s| s.words.clone()));
                    row.extend(inner.iter().map(|t| render(std::slice::from_ref(t))));
                    row
                })
                .collect();
            let v: Vec<Vec<&str>> = cells.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
            merged(group, &v.iter().map(Vec::as_slice).collect::<Vec<_>>())
        }
    };
    parts.iter().map(one).collect()
}
/// All slots, in the order of the document.
fn slots(parts: &mut [Part]) -> Vec<&mut Slot> {
    let mut out = Vec::new();
    for part in parts {
        match part {
            Part::Text(_) => {}
            Part::Line(_, s) => out.push(s),
            Part::Table(_, rows) => {
                for (_, s, inner) in rows {
                    out.extend(s.iter_mut());
                    if let Some(t) = inner {
                        out.extend(slots(std::slice::from_mut(t.as_mut())));
                    }
                }
            }
        }
    }
    out
}
/// The words of every slot as the file has them.
fn file_words(parts: &mut [Part], bytes: &[u8]) -> Vec<String> {
    fn walk(parts: &[Part], out: &mut Vec<Option<usize>>) {
        for part in parts {
            match part {
                Part::Text(_) => out.push(None),
                Part::Line(n, _) => out.push(Some(n.len() + 1)),
                Part::Table(group, rows) => {
                    out.push(None); // the paragraph that holds the table
                    for (n, (_, s, inner)) in rows.iter().enumerate() {
                        out.extend((n == 0 && !group.is_empty()).then_some(None)); // the merged label
                        out.push(None);
                        out.extend(s.iter().map(|_| Some(0)));
                        if let Some(t) = inner {
                            walk(std::slice::from_ref(t), out);
                        }
                    }
                }
            }
        }
    }
    let mut kinds = Vec::new();
    walk(parts, &mut kinds);
    let d = read(bytes).unwrap();
    assert_eq!(d.paras.len(), kinds.len());
    d.paras.iter().zip(kinds).filter_map(|(p, k)| k.map(|k| p.text()[k..].trim().to_string())).collect()
}

/// `이름=없음*` : * typed by the person
fn brief(parts: &[Part]) -> String {
    let slot = |s: &Slot| format!("{}{}#{}", s.words, if s.mine { "*" } else { "" }, s.id);
    let one = |x: &Part| match x {
        Part::Text(t) => t.to_string(),
        Part::Line(n, s) => format!("{n}: {}", slot(s)),
        Part::Table(group, rows) => {
            let row = |(n, s, i): &(&str, Vec<Slot>, Option<Box<Part>>)| {
                format!("{n}|{}{}", s.iter().map(slot).collect::<Vec<_>>().join("|"), i.as_ref().map_or(String::new(), |t| brief(std::slice::from_ref(t))))
            };
            format!("[{group}: {}]", rows.iter().map(row).collect::<Vec<_>>().join(" / "))
        }
    };
    parts.iter().map(one).collect::<Vec<_>>().join("  ;  ")
}

/// Every slot as somebody sees it who does not know its history: for a line the four around it;
/// for a cell the two texts above the table, the names of all rows, and its own row and column (with
/// all of the row's words when the name is empty or not the only one) — and the words in it.
/// `lines`: a line above the table counts as well as a text.
fn seen_as(parts: &[Part], lines: bool) -> Vec<String> {
    fn cells(head: &str, rows: &[(&'static str, Vec<Slot>, Option<Box<Part>>)], out: &mut Vec<String>) {
        let names: Vec<&str> = rows.iter().map(|r| r.0).collect();
        for (n, (name, slots, inner)) in rows.iter().enumerate() {
            // the only row under a merged label is known by it
            let alone = !name.is_empty() && names.iter().filter(|x| *x == name).count() == 1 || rows.len() == 1 && head.ends_with("가족");
            let row = if alone { String::new() } else { format!("{:?}", slots.iter().map(|s| &s.words).collect::<Vec<_>>()) };
            let here = format!("{head}{names:?}{n}{row}");
            out.extend(slots.iter().enumerate().map(|(i, s)| format!("{here}/{i}/{}", s.words)));
            if let Some(Part::Table(group, rows)) = inner.as_deref() {
                cells(&format!("{here}{group}"), rows, out);
            }
        }
    }
    let all: Vec<String> = parts.iter().map(|x| render(std::slice::from_ref(x))).collect();
    // of a table beside a line: that it is one, and its size
    let near = |i: Option<usize>| match i.and_then(|i| parts.get(i)) {
        Some(Part::Table(group, rows)) => format!("표 {}x{}", rows.len(), 1 + !group.is_empty() as usize + rows[0].1.len() + rows[0].2.is_some() as usize),
        // its words may have been corrected: `이름: 김철수` and `이름: 홍길동` are the same neighbour
        Some(Part::Line(n, _)) => format!("{n}:"),
        Some(Part::Text(t)) => t.to_string(),
        None => String::new(),
    };
    let mut out = Vec::new();
    let mut head = String::new();
    for (i, part) in parts.iter().enumerate() {
        match part {
            // two titles deep: `아버지 / 인적사항:`
            Part::Text(t) => head = format!("{}/{t}", head.rsplit('/').next().unwrap()),
            Part::Line(..) => {
                out.push([near(i.checked_sub(2)), "^".into(), near(i.checked_sub(1)), all[i].clone(), near(Some(i + 1)), "v".into(), near(Some(i + 2))].concat());
                if lines {
                    head = all[i].clone();
                }
            }
            Part::Table(group, rows) => cells(&format!("{head}{group}"), rows, &mut out),
        }
    }
    out
}

/// The model has no slot for the cell of a row's name.
fn in_name_column(d: &geul_core::Doc, para: usize) -> bool {
    let geul_core::doc::Home::Cell { table, cell } = d.paras[para].home else { return false };
    let grouped = d.cell_text(table, 0) == "가족";
    d.tables[table].cells[cell].col < 1 + grouped as u32
}

/// Thousands of small forms full of repeats, filled by the tool and then edited by a person who
/// likes to type the very words the tool used. No word of the person may go, ever, except where
/// the person typed the same words into the same place again, or made the place again just the same.
#[test]
fn z_no_word_of_a_person_is_ever_lost() {
    // More of them: GEUL_RUNS=40000 GEUL_SEED=7 cargo test --release --test undo
    let number = |n: &str, or: u64| std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (total, seed) = (number("GEUL_RUNS", 4000), number("GEUL_SEED", 1));
    let mut m = Model { dice: Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1), next: 0 };
    let (mut runs, mut back, mut could, mut remade) = (0, [0; 2], [0; 2], 0);
    while runs < total as usize {
        let mut form: Vec<Part> = (0..2 + m.dice.roll(5)).map(|_| m.part(false, true)).collect();
        let original = pack(&render(&form));
        let d = read(&original).unwrap();
        let bl = blank::find(&d);
        let ans: Vec<Answer> = bl
            .iter()
            .filter(|b| b.refused.is_none() && !in_name_column(&d, b.at.0))
            .filter(|_| m.dice.roll(3) > 0)
            .enumerate()
            // every other form gets different words everywhere, as real ones mostly do
            .map(|(n, b)| (b, if runs % 2 == 0 { WORDS[runs / 2 % 3].to_string() } else { format!("값{n}") }))
            .map(|(b, v)| Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: v })
            .collect();
        if ans.is_empty() {
            continue;
        }
        runs += 1;
        let ok: Vec<String> = ans.iter().map(|a| a.id.clone()).collect();
        let plan = fill::plan(&d, &bl, &sha256_hex(&original), &ans, &ok).unwrap();
        let copy = edit::apply(&original, &d, &plan.edits).unwrap();
        let file = || File { name: "a".into(), sha256: String::new() };
        let changes = record::changes(&d, &read(&copy).unwrap(), &plan, &|_| String::new()).unwrap();
        let by = By { kind: "mcp".into(), name: "t".into() };
        let r = Record { format: record::FORMAT.into(), requests: vec![Request { id: "r".into(), at: "x".into(), by, feature: "blank.fill".into(), from: file(), to: file(), changes, edits: vec![] }] };
        assert_eq!(undone(&copy, &r).2, 0, "a clean copy goes back whole");
        let now = file_words(&mut form, &copy);
        let mut tools = std::collections::BTreeMap::new();
        for (s, w) in slots(&mut form).into_iter().zip(now) {
            if !w.is_empty() {
                tools.insert(s.id, w.clone());
            }
            s.words = w;
        }
        let filled = [false, true].map(|l| seen_as(&form, l).into_iter().collect::<std::collections::HashSet<_>>());
        let was = form.clone();
        // ---- the person, who also likes to repeat what the tool wrote
        let known: Vec<String> = tools.values().cloned().chain(WORDS.map(String::from)).collect();
        let mut edits = Vec::new();
        for _ in 0..1 + m.dice.roll(4) {
            let what = m.dice.roll(9);
            edits.push(what);
            match what {
                0..=2 => {
                    let word = if what == 2 { String::new() } else { known[m.dice.roll(known.len())].clone() };
                    let mut all = slots(&mut form);
                    if !all.is_empty() {
                        let i = m.dice.roll(all.len());
                        *all[i] = Slot { words: word, mine: true, id: all[i].id };
                    }
                }
                3 => {
                    let mut all = slots(&mut form);
                    if all.len() > 1 {
                        // moves an answer by hand
                        let (i, j) = (m.dice.roll(all.len()), m.dice.roll(all.len()));
                        if i != j {
                            all[j].words = all[i].words.clone();
                            all[i].words.clear();
                            (all[i].mine, all[j].mine) = (true, true);
                        }
                    }
                }
                4 if form.len() > 1 => {
                    let (i, j) = (m.dice.roll(form.len()), m.dice.roll(form.len()));
                    form.swap(i, j);
                }
                5 if form.len() > 1 => {
                    let i = m.dice.roll(form.len());
                    form.remove(i);
                }
                6 => {
                    let new = if m.dice.roll(2) == 0 { m.part(true, true) } else { form[m.dice.roll(form.len())].clone() };
                    let mut new = [new];
                    for s in slots(&mut new) {
                        m.next += 1;
                        *s = Slot { words: if m.dice.roll(2) == 0 { String::new() } else { known[m.dice.roll(known.len())].clone() }, mine: true, id: m.next };
                    }
                    let [new] = new;
                    let i = m.dice.roll(form.len() + 1);
                    form.insert(i, new);
                }
                _ => {
                    let i = m.dice.roll(form.len());
                    if let Part::Table(_, rows) = &mut form[i] {
                        let n = m.dice.roll(rows.len());
                        match what {
                            7 if rows.len() > 1 => drop(rows.remove(n)),
                            7 => {}
                            _ => {
                                let mut new = rows[n].clone();
                                for s in &mut new.1 {
                                    m.next += 1;
                                    *s = Slot { words: known[m.dice.roll(known.len())].clone(), mine: true, id: m.next };
                                }
                                new.2 = None;
                                if rows[n].2.is_none() {
                                    rows.insert(m.dice.roll(rows.len() + 1), new);
                                }
                            }
                        }
                    }
                }
            }
        }
        let person = pack(&render(&form));
        let u = record::undo(&person, &r, &|_| true).unwrap();
        let after = file_words(&mut form.clone(), &u.bytes);
        let shown = form.clone();
        // Made again to look just as the tool had left it: nobody can tell the difference.
        let looks: Vec<bool> = seen_as(&form, false).iter().zip(seen_as(&form, true)).map(|(a, b)| filled[0].contains(a) || filled[1].contains(&b)).collect();
        for ((s, w), looks) in slots(&mut form).into_iter().zip(after).zip(looks) {
            if s.mine {
                let again = tools.get(&s.id) == Some(&s.words) || looks && !s.words.is_empty();
                remade += (again && w != s.words) as usize;
                assert!(w == s.words || again, "run {runs}, edits {edits:?}: the person's {:?} (slot {}) became {w:?}\ntool   {}\nperson {}\nrestored {:?} kept {:?}\n{}", s.words, s.id, brief(&was), brief(&shown), u.restored, u.kept, r.requests[0].changes.iter().map(|c| format!("{} {:?} {:?} same {}\n", c.blank, c.at, c.to, match &c.near { record::Near::Cell { alike, .. } | record::Near::Body { alike, .. } => format!("{}/{} {}", alike.nth, alike.of, alike.same) })).collect::<String>());
            } else if !s.words.is_empty() {
                could[runs % 2] += 1;
                back[runs % 2] += w.is_empty() as usize;
            }
        }
    }
    eprintln!("words of the tool that nobody touched, taken back: {} of {} where all differ, {} of {} where all are the same; made again just the same: {remade}", back[0], could[0], back[1], could[1]);
    assert!(back[0] * 5 > could[0] * 2, "undo still has to be of use: {back:?} of {could:?}");
}
