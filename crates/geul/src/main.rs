mod actor;
mod api;
mod args;
mod config;
mod files;
mod mcp;
mod registry;
mod rpc;
mod schema;
mod selftest;
mod work;

use geul_core::{Code, Error};
use registry::{Context, FEATURES};
use serde_json::Value;
use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let name = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    let ctx = Context { fence: Default::default(), actor: actor::Actor { kind: "cli", name } };
    match words[..] {
        [] | ["help" | "--help" | "-h"] => {
            print!("{}", help());
            ExitCode::SUCCESS
        }
        ["--version" | "-V"] => {
            println!("geul {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["worker"] => work::worker(),
        ["mcp"] => ended(mcp::run()),
        ["serve"] => ended(api::run(api::default_socket())),
        ["serve", "--socket", path] => ended(api::run(path.into())),
        ["tool", "api"] => {
            println!("{}", serde_json::to_string_pretty(&api::document()).expect("JSON"));
            ExitCode::SUCCESS
        }
        ["tool", "list"] => {
            for f in FEATURES {
                println!("{:<14}{}", f.name, f.summary);
            }
            ExitCode::SUCCESS
        }
        ["tool", "help", name] | [name, "help" | "--help"] if registry::find(name).is_some() => {
            print!("{}", args::usage(registry::find(name).expect("checked")));
            ExitCode::SUCCESS
        }
        ["tool", "call", name] => finish(from_stdin().and_then(|p| work::within(ctx, name, p))),
        ["tool", "call", name, json] => finish(parse(json).and_then(|p| work::within(ctx, name, p))),
        ["selftest", ref rest @ ..] => selftest::run(rest),
        [group, verb, ref rest @ ..] => {
            let name = format!("{group}.{verb}");
            match registry::find(&name) {
                Some(f) if rest.contains(&"--help") => {
                    print!("{}", args::usage(f));
                    ExitCode::SUCCESS
                }
                Some(f) => finish(args::params(f, rest).and_then(|p| work::within(ctx, &name, p))),
                None => finish(Err(unknown(&name))),
            }
        }
        [one] => finish(Err(unknown(one))),
    }
}

fn ended(r: std::io::Result<()>) -> ExitCode {
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            eprintln!("geul: {e}");
            ExitCode::from(1)
        }
        _ => ExitCode::SUCCESS,
    }
}

fn unknown(name: &str) -> Error {
    Error::new(Code::NotFound, format!("없는 기능입니다: {name}. 목록은 geul tool list")) 
}

fn parse(json: &str) -> Result<Value, Error> {
    serde_json::from_str(json).map_err(|e| Error::new(Code::BadParams, format!("JSON이 아닙니다 ({e})")))
}

fn from_stdin() -> Result<Value, Error> {
    let mut s = String::new();
    std::io::stdin().take(16 << 20).read_to_string(&mut s).map_err(|e| Error::new(Code::BadParams, e.to_string()))?;
    parse(&s)
}

/// JSON on stdout, errors as JSON on stderr. Exit: 0 done, 2 bad call, 3 not found or changed,
/// 4 the save check refused, 5 a document this tool does not handle, 1 anything else.
fn finish(result: Result<Value, Error>) -> ExitCode {
    match result {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).expect("JSON"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", serde_json::to_string_pretty(&serde_json::json!({"error": e})).expect("JSON"));
            ExitCode::from(match e.code {
                Code::BadParams => 2,
                Code::NotFound | Code::Conflict => 3,
                Code::CheckFailed => 4,
                Code::Unsupported | Code::TooLarge | Code::BrokenFile => 5,
                Code::Failed | Code::Timeout => 1,
            })
        }
    }
}

fn help() -> String {
    let mut s = String::from(
        "geul — 한글 문서(.hwp, .hwpx)를 만들고 고칩니다. 원본은 바꾸지 않고 새 파일로 저장합니다.\n\n쓰는 법:\n",
    );
    for f in FEATURES {
        s += &format!("  geul {:<44}{}\n", args::synopsis(f), f.summary);
    }
    s += "\n  geul tool list | tool help <기능> | tool call <기능> '<JSON>' | tool api\n";
    s += "  geul mcp                 AI 도구에 붙이기 (stdio)\n  geul serve               이 계정만 쓰는 로컬 API (소켓)\n";
    s
}
