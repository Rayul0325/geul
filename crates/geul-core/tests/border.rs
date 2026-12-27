//! The core gets bytes and gives bytes. Nothing in it may reach files, the network, other
//! programs, the clock, or the engine.
#[test]
fn core_touches_nothing_outside() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let banned = [
        "std::fs", "std::net", "std::process", "std::env", "std::time", "SystemTime", "Instant::now", " File::", "(File::", "println!", "eprintln!",
        "rhwp::", "geul::", "unsafe",
    ];
    let mut files = 0;
    for f in std::fs::read_dir(src).unwrap() {
        let f = f.unwrap().path();
        let text = std::fs::read_to_string(&f).unwrap();
        files += 1;
        for b in banned {
            assert!(!text.contains(b), "{} uses {b}", f.display());
        }
    }
    assert!(files >= 10);
    let manifest = include_str!("../Cargo.toml");
    let deps: Vec<&str> = manifest.split("[dependencies]").nth(1).unwrap().split("[dev-").next().unwrap().lines().filter_map(|l| l.split_once(" =").map(|d| d.0)).collect();
    assert_eq!(deps, ["cfb", "flate2", "serde", "sha2"]);
}
