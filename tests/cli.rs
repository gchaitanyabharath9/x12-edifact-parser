//! The `validate` subcommand and `dump` with several interchanges.

use std::path::PathBuf;
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_x12-edifact-parser"))
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

/// Write `contents` to a file in the target directory, unique per test.
fn temp_file(name: &str, contents: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, contents).unwrap();
    path
}

#[test]
fn validate_reports_ok_for_each_fixture() {
    let out = run(&[
        "validate",
        "tests/fixtures/x12_850.edi",
        "tests/fixtures/edifact_orders.edi",
    ]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout(&out),
        "tests/fixtures/x12_850.edi: ok (1 interchange(s), 12 segment(s))\n\
         tests/fixtures/edifact_orders.edi: ok (1 interchange(s), 17 segment(s))\n"
    );
}

#[test]
fn validate_prints_envelope_errors_with_byte_offsets() {
    let x12 = include_str!("fixtures/x12_850.edi").replace("SE*8*0001", "SE*7*0001");
    let offset = x12.find("SE*7").unwrap();
    let bad = temp_file("bad_se.edi", &x12);
    let good = "tests/fixtures/x12_810.edi";
    let out = run(&["validate", bad.to_str().unwrap(), good]);
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        format!(
            "{}: byte {offset}: SE01 declares \"7\" but 8 were counted",
            bad.display()
        )
    );
    assert_eq!(
        lines[1],
        format!("{good}: ok (1 interchange(s), 12 segment(s))")
    );
}

#[test]
fn validate_handles_several_interchanges_and_numeric_option() {
    let x12 = include_str!("fixtures/x12_850.edi").replace("IEA*1*000000101", "IEA*1*101");
    let orders = include_str!("fixtures/edifact_orders.edi");
    let both = temp_file("two.edi", &format!("{x12}{orders}"));
    let path = both.to_str().unwrap();

    let strict = run(&["validate", path]);
    assert_eq!(strict.status.code(), Some(1));
    assert!(stdout(&strict).contains("ISA13=\"000000101\" but IEA02=\"101\""));

    let numeric = run(&["validate", "--numeric-control-numbers", path]);
    assert_eq!(numeric.status.code(), Some(0));
    assert_eq!(
        stdout(&numeric),
        format!("{path}: ok (2 interchange(s), 29 segment(s))\n")
    );

    let dump = run(&["dump", path]);
    assert_eq!(dump.status.code(), Some(1), "dump has no numeric option");
    let fixed = temp_file(
        "two_ok.edi",
        &format!("{}{orders}", include_str!("fixtures/x12_850.edi")),
    );
    let dump = run(&["dump", fixed.to_str().unwrap()]);
    assert_eq!(dump.status.code(), Some(0));
    assert_eq!(stdout(&dump).lines().count(), 29);
}

#[test]
fn validate_usage_and_missing_files() {
    assert_eq!(run(&["validate"]).status.code(), Some(2));
    assert_eq!(run(&["validate", "--bogus", "x"]).status.code(), Some(2));
    assert_eq!(run(&["frobnicate", "x"]).status.code(), Some(2));
    let out = run(&["validate", "no/such/file.edi"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).starts_with("no/such/file.edi: cannot read:"));
}
