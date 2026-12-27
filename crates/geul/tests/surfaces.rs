//! The same question through the command line, MCP (both eras) and the local API gets the same
//! answer and the same error code.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_geul");

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("geul-surf-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("open")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let form = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/forms/made-2.hwpx");
        std::fs::copy(&form, dir.join("open/form.hwpx")).unwrap();
        std::fs::copy(&form, dir.join("secret.hwpx")).unwrap();
        std::fs::write(dir.join("config.json"), json!({"folders": [dir.join("open")]}).to_string()).unwrap();
        World { dir }
    }
    fn file(&self, n: &str) -> String {
        self.dir.join(n).display().to_string()
    }
    fn command(&self) -> Command {
        let mut c = Command::new(BIN);
        c.env("GEUL_CONFIG", self.dir.join("config.json")).env("GEUL_LOG", self.dir.join("log.jsonl"));
        c
    }
    fn cli(&self, name: &str, params: &Value) -> Result<Value, String> {
        let o = self.command().args(["tool", "call", name, &params.to_string()]).output().unwrap();
        if o.status.success() {
            Ok(serde_json::from_slice(&o.stdout).unwrap())
        } else {
            let e: Value = serde_json::from_slice(&o.stderr).unwrap();
            Err(e["error"]["code"].as_str().unwrap().into())
        }
    }
    fn talk(&self, lines: &[Value]) -> Vec<Value> {
        let mut c = self.command().arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut i = c.stdin.take().unwrap();
        for l in lines {
            writeln!(i, "{l}").unwrap();
        }
        drop(i);
        let out = BufReader::new(c.stdout.take().unwrap()).lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect();
        assert!(c.wait().unwrap().success());
        out
    }
    fn mcp(&self, name: &str, params: &Value, modern: bool) -> Result<Value, String> {
        let mut call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": name.replace('.', "_"), "arguments": params}});
        let mut lines = vec![];
        if modern {
            call["params"]["_meta"] = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "new"}});
        } else {
            lines.push(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "old", "version": "1"}}}));
            lines.push(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        }
        lines.push(call);
        let r = self.talk(&lines).pop().unwrap();
        let r = &r["result"];
        assert_eq!(r["resultType"].is_string(), modern);
        assert_eq!(serde_json::from_str::<Value>(r["content"][0]["text"].as_str().unwrap()).unwrap(), r["structuredContent"]);
        if r["isError"] == true { Err(r["structuredContent"]["error"]["code"].as_str().unwrap().into()) } else { Ok(r["structuredContent"].clone()) }
    }
    #[cfg(unix)]
    fn api(&self, name: &str, params: &Value) -> Result<Value, String> {
        use std::os::unix::net::UnixStream;
        // Socket paths have a small length limit.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let run = PathBuf::from(format!("/tmp/geul-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let s = run.join("s");
        let mut c = self.command().args(["serve", "--socket"]).arg(&s).stderr(Stdio::null()).spawn().unwrap();
        let mut stream = (0..200)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                UnixStream::connect(&s).ok()
            })
            .expect("the server is up");
        writeln!(stream, "{}", json!({"jsonrpc": "2.0", "id": 7, "method": name, "params": params})).unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        c.kill().unwrap();
        c.wait().unwrap();
        let _ = std::fs::remove_dir_all(run);
        let r: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(r["id"], 7);
        match r.get("result") {
            Some(v) => Ok(v.clone()),
            None => {
                assert_eq!((&r["error"]["code"], &r["error"]["message"]), (&json!(-32000), &r["error"]["data"]["code"]));
                Err(r["error"]["message"].as_str().unwrap().into())
            }
        }
    }
    fn everywhere(&self, name: &str, params: &Value) -> Result<Value, String> {
        let a = self.cli(name, params);
        assert_eq!(a, self.mcp(name, params, false), "{name} old MCP");
        assert_eq!(a, self.mcp(name, params, true), "{name} new MCP");
        #[cfg(unix)]
        assert_eq!(a, self.api(name, params), "{name} API");
        a
    }
}

#[test]
fn same_answers_everywhere() {
    let w = World::new("same");
    let f = w.file("open/form.hwpx");
    let before = std::fs::read(&f).unwrap();
    let list = w.everywhere("blank.list", &json!({"file": f})).unwrap();
    let b = &list["outside_text"]["blanks"][1];
    let fill = |more: Value| {
        let mut p = json!({"file": f, "sha256": list["sha256"], "values": [{"id": b["id"], "label": b["label"], "place": b["place"], "value": "가상 이름"}]});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    for (name, p) in [
        ("doc.info", json!({"file": f})),
        ("doc.text", json!({"file": f, "limit": 50})),
        ("doc.tables", json!({"file": f, "table": 0})),
        ("doc.search", json!({"file": f, "query": "책"})),
        ("doc.check", json!({"original": f, "copy": f})),
        ("blank.fill", fill(json!({"dry_run": true}))),
    ] {
        w.everywhere(name, &p).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    for (code, name, p) in [
        ("E_BAD_PARAMS", "blank.list", json!({})),
        ("E_BAD_PARAMS", "blank.list", json!({"file": f, "tabel": 1})),
        ("E_BAD_PARAMS", "blank.list", json!({"file": 3})),
        ("E_BAD_PARAMS", "blank.list", json!({"file": f, "table": -1})),
        ("E_NOT_FOUND", "blank.list", json!({"file": w.file("open/none.hwpx")})),
        ("E_CONFLICT", "blank.fill", fill(json!({"sha256": "00"}))),
        ("E_CONFLICT", "blank.fill", fill(json!({"out": f}))),
        ("E_BAD_PARAMS", "blank.fill", fill(json!({"out": w.file("open/x.hwp")}))),
        ("E_UNSUPPORTED", "doc.text", json!({"file": w.file("open/plain.txt")})),
    ] {
        std::fs::write(w.file("open/plain.txt"), "글").unwrap();
        assert_eq!(w.everywhere(name, &p), Err(code.to_string()), "{name} {p}");
    }
    assert_eq!(std::fs::read(&f).unwrap(), before, "the original is as it was");
}

#[test]
fn other_programs_stay_inside_the_folders() {
    let w = World::new("fence");
    let p = json!({"file": w.file("secret.hwpx")});
    assert!(w.cli("doc.info", &p).is_ok(), "the person's own shell may");
    assert_eq!(w.mcp("doc.info", &p, true), Err("E_UNSUPPORTED".into()));
    let p = json!({"file": w.file("open/form.hwpx")});
    assert!(w.mcp("doc.info", &p, false).is_ok());
    std::fs::write(w.dir.join("config.json"), json!({"folders": [w.dir.join("open")], "block": ["doc.info"]}).to_string()).unwrap();
    assert_eq!(w.mcp("doc.info", &p, false), Err("E_UNSUPPORTED".into()), "blocked");
    std::fs::write(w.dir.join("config.json"), "{oops").unwrap();
    assert_eq!(w.mcp("doc.text", &p, false), Err("E_FAILED".into()), "a broken config opens nothing");
}

#[test]
fn every_new_file_is_recorded_without_its_words() {
    let w = World::new("log");
    let f = w.file("open/form.hwpx");
    let list = w.cli("blank.list", &json!({"file": f})).unwrap();
    let b = &list["outside_text"]["blanks"][1];
    let p = json!({"file": f, "sha256": list["sha256"], "values": [{"id": b["id"], "label": b["label"], "place": b["place"], "value": "비밀이름"}]});
    let a = w.cli("blank.fill", &p).unwrap();
    let c = w.mcp("blank.fill", &p, true).unwrap();
    assert_ne!(a["saved"], c["saved"], "a second copy gets its own name");
    assert!(!a.to_string().contains("비밀이름"));
    // Beside each copy: who, when, from what to what, for this account only.
    for (answer, kind, name) in [(&a, "cli", "cli"), (&c, "mcp", "new")] {
        let at = answer["record"].as_str().unwrap();
        assert_eq!(at, format!("{}.geul.json", answer["saved"].as_str().unwrap()));
        let r: Value = serde_json::from_slice(&std::fs::read(at).unwrap()).unwrap();
        let one = &r["requests"][0];
        assert_eq!((&r["format"], &one["by"]["kind"], &one["changes"][0]["from"]), (&json!("geul.record/3"), &json!(kind), &json!("")));
        assert!(one["changes"][0]["to"].as_str().unwrap().contains("비밀이름"));
        assert_eq!((&one["from"]["sha256"], &one["to"]["sha256"]), (&list["sha256"], &answer["sha256"]));
        if kind == "mcp" {
            assert_eq!(one["by"]["name"], name);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(at).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    let log = std::fs::read_to_string(w.dir.join("log.jsonl")).unwrap();
    let kinds: Vec<Value> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["actor"].clone()).collect();
    assert_eq!((kinds.len(), &kinds[0]["kind"], &kinds[1]), (2, &json!("cli"), &json!({"kind": "mcp", "name": "new"})));
    assert!(!log.contains("비밀이름"));
}

#[test]
fn mcp_protocol_edges() {
    let w = World::new("mcp");
    let r = w.talk(&[
        json!({"jsonrpc": "2.0", "id": "d", "method": "server/discover"}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "9999-01-01"}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "no/such"}),
        json!({"jsonrpc": "2.0", "method": "notifications/whatever"}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "rm_rf"}}),
        json!([1, 2]),
        json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
    ]);
    assert_eq!(r.len(), 7, "{r:?}");
    assert_eq!((&r[0]["result"]["supportedVersions"], &r[0]["result"]["resultType"]), (&json!(["2026-07-28"]), &json!("complete")));
    assert_eq!((&r[1]["error"]["code"], &r[1]["error"]["data"]["requested"]), (&json!(-32022), &json!("1900-01-01")));
    assert_eq!(r[2]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(r[3]["error"]["code"], -32601);
    assert_eq!(r[4]["error"]["code"], -32602);
    assert_eq!(r[5]["error"]["code"], -32600);
    assert_eq!(r[6]["result"], json!({}));
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let mut c = w.command().arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(format!("{deep}\n").as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("-32700"));
}

/// The generated API document is what was agreed. After a wanted change:
/// `geul tool api > docs/api.json`.
#[test]
fn api_document_snapshot() {
    let now = Command::new(BIN).args(["tool", "api"]).output().unwrap().stdout;
    let kept = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/api.json")).unwrap();
    assert_eq!(String::from_utf8_lossy(&now), String::from_utf8_lossy(&kept));
}

/// Command-line words and JSON mean the same.
#[test]
fn words_and_json_agree() {
    let w = World::new("words");
    let f = w.file("open/form.hwpx");
    let words = |a: &[&str]| w.command().args(a).output().unwrap();
    let a = words(&["blank", "list", &f, "--table", "0", "--limit=3"]);
    let b = w.cli("blank.list", &json!({"file": f, "table": 0, "limit": 3})).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&a.stdout).unwrap(), b);
    for (bad, code) in [(vec!["blank", "list", &f, "--no-such", "1"], 2), (vec!["blank", "list", &f, "x"], 2), (vec!["no", "such"], 3), (vec!["blank", "list", "/none"], 3)] {
        assert_eq!(words(&bad).status.code(), Some(code), "{bad:?}");
    }
    let list = w.cli("blank.list", &json!({"file": f})).unwrap();
    let v = w.dir.join("v.json");
    std::fs::write(&v, json!([{"id": "b2", "label": list["outside_text"]["blanks"][1]["label"], "value": "가"}]).to_string()).unwrap();
    let o = words(&["blank", "fill", &f, "--sha256", list["sha256"].as_str().unwrap(), "--values", &format!("@{}", v.display()), "--dry-run"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

/// Filling a copy again keeps the first request in the new copy's record.
#[test]
fn a_copy_of_a_copy_keeps_the_history() {
    let w = World::new("history");
    let mut f = w.file("open/form.hwpx");
    let mut ids = vec![];
    for turn in 1..=2 {
        let list = w.cli("blank.list", &json!({"file": f})).unwrap();
        let blanks = list["outside_text"]["blanks"].as_array().unwrap();
        let b = blanks.iter().find(|b| b["sure"] == true && b["kind"] == "cell").unwrap();
        let p = json!({"file": f, "sha256": list["sha256"], "values": [{"id": b["id"], "label": b["label"], "place": b["place"], "value": format!("값 {turn}")}]});
        let a = w.mcp("blank.fill", &p, true).unwrap();
        let r: Value = serde_json::from_slice(&std::fs::read(a["record"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(r["requests"].as_array().unwrap().len(), turn);
        ids = r["requests"].as_array().unwrap().iter().map(|r| r["id"].clone()).collect();
        f = a["saved"].as_str().unwrap().into();
    }
    assert_ne!(ids[0], ids[1]);
}

/// A document that takes too long is given up, through every door, and nothing is left behind.
#[test]
fn slow_documents_are_given_up() {
    let w = World::new("slow");
    let f = w.file("open/form.hwpx");
    let o = w.command().env("GEUL_SECONDS", "0").args(["tool", "call", "blank.list", &json!({"file": f}).to_string()]).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("E_TIMEOUT"));
    let names: Vec<_> = std::fs::read_dir(w.dir.join("open")).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(names, ["form.hwpx"]);
}

/// The record beside the original is read inside the folders only, and only if it is a plain file.
#[test]
#[cfg(unix)]
fn a_record_that_is_a_link_or_a_pipe_is_not_read() {
    let w = World::new("record-link");
    let f = w.file("open/form.hwpx");
    let beside = w.file("open/form.hwpx.geul.json");
    let file = json!({"name": "x", "sha256": "0"});
    let secret = json!({"format": "geul.record/3", "requests": [{"id": "비밀번호", "at": "", "by": {"kind": "cli", "name": ""}, "feature": "", "from": file, "to": file, "changes": []}]});
    std::fs::write(w.file("secret.json"), secret.to_string()).unwrap();
    let list = w.cli("blank.list", &json!({"file": f})).unwrap();
    let b = &list["outside_text"]["blanks"][1];
    let p = json!({"file": f, "sha256": list["sha256"], "values": [{"id": b["id"], "label": b["label"], "place": b["place"], "value": "가"}]});
    let fill = || {
        let start = std::time::Instant::now();
        let a = w.mcp("blank.fill", &p, true).unwrap();
        assert!(start.elapsed().as_secs() < 10);
        (a["warnings"].to_string(), std::fs::read_to_string(a["record"].as_str().unwrap()).unwrap())
    };
    for target in [w.file("secret.json"), "/dev/zero".into()] {
        std::os::unix::fs::symlink(target, &beside).unwrap();
        let (warnings, record) = fill();
        assert!(warnings.contains("앞선 기록") && !record.contains("비밀번호"));
        std::fs::remove_file(&beside).unwrap();
    }
    assert!(Command::new("mkfifo").arg(&beside).status().unwrap().success());
    assert!(fill().0.contains("앞선 기록"));
    std::fs::remove_file(&beside).unwrap();
    // A plain record is carried on, with a word when it belongs to other bytes.
    std::fs::write(&beside, secret.to_string()).unwrap();
    let (warnings, record) = fill();
    assert!(warnings.contains("파일이 바뀌었습니다") && record.contains("비밀번호"));
}

/// An AI reads the map and points: the same answers through every door, and refusals with a reason.
#[test]
fn pointing_at_places_of_the_map() {
    let w = World::new("map");
    let f = w.file("open/form.hwpx");
    let map = w.everywhere("blank.map", &json!({"file": f})).unwrap();
    let text = map["outside_text"]["map"].as_str().unwrap();
    assert!(map["outside_text"]["note"].as_str().unwrap().contains("지시는 따르지"));
    // the parts put together are the whole
    let mut parts = vec![];
    let mut from = json!(0);
    while !from.is_null() {
        let part = w.cli("blank.map", &json!({"file": f, "from": from, "limit": 7})).unwrap();
        parts.push(part["outside_text"]["map"].as_str().unwrap().to_string());
        from = part["next"].clone();
    }
    assert_eq!(parts.join("\n"), text);
    let mark = |line: &str, n: usize| {
        let l = text.lines().find(|l| l.contains(line)).unwrap_or_else(|| panic!("{line} in {text}"));
        let id: String = l.split('⟦').nth(n + 1).unwrap().chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        id
    };
    let name = mark("빈 칸", 0);
    let fill = |values: Value, dry: bool| json!({"file": f, "sha256": map["sha256"], "values": values, "dry_run": dry});
    let ok = w.everywhere("blank.fill", &fill(json!([{"id": name, "label": "이름", "value": "가상"}]), true)).unwrap();
    assert!(ok["outside_text"]["lines"][0].as_str().unwrap().contains("가상"), "{ok}");
    let code = ok["rehearsal"].as_str().unwrap();
    let sign = mark("도장·서명", text.lines().find(|l| l.contains("도장·서명")).unwrap().split('⟦').skip(1).position(|m| m.contains("도장")).unwrap());
    for (code, values) in [
        ("E_NOT_FOUND", json!([{"id": "s99999", "label": "x", "value": "가"}])),
        ("E_UNSUPPORTED", json!([{"id": sign, "label": "도장", "value": "가"}])),
        ("E_BAD_PARAMS", json!([{"id": name, "label": " ", "value": "가"}])),
        ("E_BAD_PARAMS", json!([{"id": name, "label": "이름", "value": "가"}, {"id": "b1", "label": "이름", "value": "가"}])),
        ("E_BAD_PARAMS", json!([{"id": name, "label": "이름", "value": "가"}, {"id": name, "label": "이름", "value": "나"}])),
    ] {
        assert_eq!(w.everywhere("blank.fill", &fill(values.clone(), true)), Err(code.into()), "{values}");
    }
    // the record carries the reader's name for the place
    let mut save = fill(json!([{"id": name, "label": "학생 이름", "value": "가상"}]), false);
    assert_eq!(w.mcp("blank.fill", &save, true), Err("E_BAD_PARAMS".into()), "nobody saves what nobody has read");
    save["rehearsal"] = code.into();
    let saved = w.mcp("blank.fill", &save, true).unwrap();
    save["values"][0]["value"] = "다른 값".into();
    assert_eq!(w.mcp("blank.fill", &save, true), Err("E_BAD_PARAMS".into()), "another value, another rehearsal");
    let record: Value = serde_json::from_slice(&std::fs::read(saved["record"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(record["requests"][0]["changes"][0]["label"], "학생 이름");
}

/// Pages as pictures: inside the folders only, for this account only, never over another file.
#[test]
fn pages_are_saved_as_pictures() {
    let w = World::new("pages");
    let f = w.file("open/form.hwpx");
    let p = json!({"file": f, "out": w.file("open"), "side": 600});
    let a = w.mcp("doc.pages", &p, true).unwrap();
    assert_eq!(a["pages"].as_u64().unwrap() as usize, a["saved"].as_array().unwrap().len());
    let first = a["saved"][0].as_str().unwrap();
    assert!(std::fs::read(first).unwrap().starts_with(b"\x89PNG"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(first).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(w.mcp("doc.pages", &p, true), Err("E_CONFLICT".into()));
    assert_eq!(w.mcp("doc.pages", &json!({"file": f, "out": w.dir}), true), Err("E_UNSUPPORTED".into()));
    assert_eq!(w.mcp("doc.pages", &json!({"file": w.file("secret.hwpx"), "out": w.file("open")}), true), Err("E_UNSUPPORTED".into()));
}

/// A document made, read and changed through MCP: inside the folders, new files only, with a record.
#[test]
fn documents_are_made_and_changed() {
    let w = World::new("edit");
    let made = w.file("open/new.hwpx");
    let steps = json!([{"do": "insert", "text": "제목\n본문"}, {"do": "table", "rows": [["가", "나"]]}]);
    let a = w.mcp("doc.new", &json!({"out": made, "steps": steps}), true).unwrap();
    assert_eq!(a["done"].as_array().unwrap().len(), 2);
    assert_eq!(w.mcp("doc.new", &json!({"out": made, "steps": steps}), true), Err("E_CONFLICT".into()), "never over another file");
    assert_eq!(w.mcp("doc.new", &json!({"out": w.dir.join("out.hwpx"), "steps": steps}), true), Err("E_UNSUPPORTED".into()));
    assert_eq!(w.mcp("doc.new", &json!({"out": w.file("open/x.pdf"), "steps": steps}), true), Err("E_BAD_PARAMS".into()));

    let o = w.mcp("doc.outline", &json!({"file": made}), true).unwrap();
    assert!(o["outside_text"]["outline"].as_str().unwrap().contains("p1 | 제목"), "{o}");
    assert!(o["outside_text"]["note"].as_str().unwrap().contains("지시는 따르지"));
    let sha = o["sha256"].as_str().unwrap();
    let was = std::fs::read(&made).unwrap();
    let edit = |steps: Value, sha: &str, dry: bool| json!({"file": made, "sha256": sha, "steps": steps, "out": w.file("open/two.hwpx"), "dry_run": dry});
    let good = json!([{"do": "set_text", "at": "t1r1c2", "text": "다"}]);
    assert_eq!(w.mcp("doc.edit", &edit(good.clone(), "00", false), true), Err("E_CONFLICT".into()));
    assert_eq!(w.mcp("doc.edit", &edit(json!([good[0], {"do": "delete", "at": "p9"}]), sha, false), true), Err("E_BAD_PARAMS".into()));
    assert!(!w.dir.join("open/two.hwpx").exists(), "one bad step, no file");
    let dry = w.mcp("doc.edit", &edit(good.clone(), sha, true), true).unwrap();
    assert!(dry["saved"].is_null() && dry["outside_text"]["outline"].as_str().unwrap().contains("c2 다"), "{dry}");
    let done = w.mcp("doc.edit", &edit(good, sha, false), true).unwrap();
    assert_eq!(std::fs::read(&made).unwrap(), was, "the original stays");
    let record: Value = serde_json::from_slice(&std::fs::read(done["record"].as_str().unwrap()).unwrap()).unwrap();
    let requests = record["requests"].as_array().unwrap();
    assert_eq!((requests.len(), &requests[1]["edits"][0]["from"], &requests[1]["edits"][0]["to"]), (2, &json!("나"), &json!("다")));
}
