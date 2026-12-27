//! 「AI가 채운 것 모두 취소」: every request can be taken back, and what a person has edited since stays.
use geul_core::blank::{self, Blank, BlankKind};
use geul_core::check::{self, Asked};
use geul_core::edit::{self, Edit};
use geul_core::fill::{self, Answer};
use geul_core::record::{self, By, File, Record, Request};
use geul_core::{Doc, read, sha256_hex};

const FORMS: [&[u8]; 4] = [
    include_bytes!("../../../testdata/forms/made-1.hwpx"),
    include_bytes!("../../../testdata/forms/made-2.hwpx"),
    include_bytes!("../../../testdata/forms/made-1.hwp"),
    include_bytes!("../../../testdata/forms/made-2.hwp"),
];

fn value(b: &Blank, n: usize) -> String {
    match b.kind {
        BlankKind::Date => "2026-03-05".into(),
        BlankKind::Box => "선택".into(),
        BlankKind::Cell => format!("값 {n}\n둘째 줄"),
        _ => format!("값 {n}"),
    }
}

/// Fill the blanks that `pick` chooses; the copy and the request that made it.
fn request(bytes: &[u8], id: &str, pick: impl Fn(usize, &Blank) -> bool) -> (Vec<u8>, Request) {
    let d = read(bytes).unwrap();
    let blanks = blank::find(&d);
    let chosen: Vec<&Blank> = blanks.iter().enumerate().filter(|(n, b)| b.sure && b.refused.is_none() && pick(*n, b)).map(|x| x.1).collect();
    assert!(!chosen.is_empty());
    let answers: Vec<Answer> =
        chosen.iter().enumerate().map(|(n, b)| Answer { id: b.id.clone(), label: b.label.clone(), place: Some(b.place.clone()), instead_of: None, value: value(b, n) }).collect();
    // dates with a printed year may refuse ours: leave those out
    let sha = sha256_hex(bytes);
    let fits = |a: &Answer| fill::plan(&d, &blanks, &sha, std::slice::from_ref(a), &[]).is_ok();
    let answers: Vec<Answer> = answers.into_iter().filter(fits).collect();
    let plan = fill::plan(&d, &blanks, &sha, &answers, &[]).unwrap();
    let copy = edit::apply(bytes, &d, &plan.edits).unwrap();
    let asked: Vec<Asked> = answers.iter().map(|a| Asked { blank: blanks.iter().find(|b| b.id == a.id).unwrap(), value: &a.value }).collect();
    check::require(bytes, &copy, &plan.edits, &asked).unwrap();
    let place = |id: &str| blanks.iter().find(|b| b.id == id).unwrap().place.clone();
    let r = Request {
        id: id.into(),
        at: "2026-12-25T00:00:00Z".into(),
        by: By { kind: "mcp".into(), name: "시험".into() },
        feature: "blank.fill".into(),
        from: File { name: "a".into(), sha256: sha },
        to: File { name: "b".into(), sha256: sha256_hex(&copy) },
        changes: record::changes(&d, &read(&copy).unwrap(), &plan, &place).unwrap(),
        edits: vec![],
    };
    (copy, r)
}

fn record(requests: Vec<Request>) -> Record {
    let r = Record { format: record::FORMAT.into(), requests };
    // through its written form, as in real use
    serde_json::from_str(&serde_json::to_string_pretty(&r).unwrap()).unwrap()
}

/// What a reader sees: words and shapes of every paragraph, and which fields are untouched.
fn seen(bytes: &[u8]) -> (Vec<Vec<(Option<char>, u32)>>, Vec<bool>) {
    let d = read(bytes).unwrap();
    (d.paras.iter().map(|p| p.items.iter().map(|i| (i.ch(), i.shape)).collect()).collect(), d.fields.iter().map(|f| f.touched).collect())
}

fn person_types(bytes: &[u8], find: impl Fn(&Doc) -> usize, text: &str) -> Vec<u8> {
    let d = read(bytes).unwrap();
    let para = find(&d);
    let end = d.paras[para].items.len();
    edit::apply(bytes, &d, &[Edit { para, range: end..end, text: text.into(), field: None }]).unwrap()
}

#[test]
fn everything_goes_back() {
    for form in FORMS {
        let (copy, r) = request(form, "r1", |_, _| true);
        assert!(r.changes.len() > 15);
        let u = record::undo(&copy, &record(vec![r]), &|_| true).unwrap();
        assert!(u.kept.is_empty(), "{:?}", u.kept);
        assert_eq!(seen(&u.bytes), seen(form));
    }
}

#[test]
fn two_requests_go_back_one_by_one_or_together() {
    for form in FORMS {
        let (one, r1) = request(form, "r1", |n, _| n % 2 == 0);
        let (two, r2) = request(&one, "r2", |_, _| true);
        let r = record(vec![r1, r2]);
        assert_eq!(seen(&record::undo(&two, &r, &|x| x.id == "r2").unwrap().bytes), seen(&one));
        let all = record::undo(&two, &r, &|_| true).unwrap();
        assert!(all.kept.is_empty(), "{:?}", all.kept);
        assert_eq!(seen(&all.bytes), seen(form));
    }
}

/// A person corrects one filled cell and one line; both stay, all else goes back.
#[test]
fn what_a_person_edited_stays() {
    for form in FORMS {
        let (copy, r) = request(form, "r1", |_, _| true);
        let edited = person_types(&copy, |d| d.paras.iter().position(|p| p.text() == "값 1\n둘째 줄" || p.text().contains("값 1")).unwrap(), " 사람이 고침");
        let u = record::undo(&edited, &record(vec![r.clone()]), &|_| true).unwrap();
        assert!(!u.kept.is_empty() && !u.restored.is_empty());
        let after = read(&u.bytes).unwrap();
        let text: String = after.paras.iter().map(|p| p.text() + "\n").collect();
        assert!(text.contains("사람이 고침") && text.contains("값 1"), "{text}");
        // Only the edited spot differs from the form.
        let (a, b) = (seen(&u.bytes).0, seen(form).0);
        assert_eq!(a.iter().zip(&b).filter(|(x, y)| x != y).count(), 1);
        // Taking back twice changes nothing more.
        let again = record::undo(&u.bytes, &record(vec![r]), &|_| true).unwrap();
        assert_eq!(seen(&again.bytes), seen(&u.bytes));
    }
}

/// An older request alone, under a newer one: what goes back is only its own, and the newer
/// request's words all stay. (Places whose surroundings the newer one filled are kept.)
#[test]
fn an_older_request_alone() {
    // side by side, and far apart: only then does anything go back
    for far in [false, true] {
        let (one, r1) = request(FORMS[0], "r1", |n, _| if far { n < 3 } else { n % 2 == 0 });
        let (two, r2) = request(&one, "r2", |n, _| !far || n > 12);
        let u = record::undo(&two, &record(vec![r1, r2]), &|x| x.id == "r1").unwrap();
        assert!(!far || !u.restored.is_empty(), "{:?}", u.kept);
        let (form, first, both, now) = (seen(FORMS[0]).0, seen(&one).0, seen(&two).0, seen(&u.bytes).0);
        for (p, n) in now.iter().enumerate() {
            assert!(*n == both[p] || both[p] == first[p] && *n == form[p], "paragraph {p}");
        }
    }
}

/// Paragraphs added above by a person: the places are found by their words.
#[test]
fn places_are_found_after_the_document_grew() {
    let (copy, r) = request(FORMS[0], "r1", |_, b| b.kind == BlankKind::Cell);
    let zip = geul_core::zip::Archive::open(&copy).unwrap();
    let name = "Contents/section0.xml";
    let xml = String::from_utf8(zip.read(zip.find(name).unwrap(), &mut Default::default()).unwrap()).unwrap();
    let second = xml.match_indices("<hp:p ").nth(1).unwrap().0;
    let line = "<hp:p id=\"0\" paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\"><hp:t>사람이 더한 줄</hp:t></hp:run></hp:p>";
    let grown = zip.rewrite(&[(name.into(), format!("{}{line}{}", &xml[..second], &xml[second..]).into_bytes())]).unwrap();
    let u = record::undo(&grown, &record(vec![r.clone()]), &|_| true).unwrap();
    assert!(u.kept.is_empty(), "{:?}", u.kept);
    assert_eq!(u.restored.len(), r.changes.len());
    let text: String = read(&u.bytes).unwrap().paras.iter().map(|p| p.text()).collect();
    assert!(text.contains("사람이 더한 줄") && !text.contains("값 1"));
}
