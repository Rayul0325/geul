//! Two programs that share no code count the same things in the same files: the answers in
//! testdata/fidelity-forms.jsonl come from an earlier one in TypeScript.
#[test]
fn same_inventory_as_the_typescript_original() {
    let answers = include_str!("../../../testdata/fidelity-forms.jsonl");
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/forms");
    let files = ["made-1.hwp", "made-1.hwpx", "made-2.hwp", "made-2.hwpx", "made-3.hwpx"];
    assert_eq!(answers.lines().count(), files.len());
    for (f, line) in files.iter().zip(answers.lines()) {
        let ours = geul_core::inventory::of(&std::fs::read(folder.join(f)).unwrap()).unwrap();
        let theirs: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_value(&ours).unwrap(), theirs, "{f}");
    }
}
