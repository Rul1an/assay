//! The Code Mode examples state what each package, request and decision shows. Run them as their
//! READMEs do, so a change to the CLI cannot leave an example describing another result.
#![cfg(unix)]
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn run(example: &str, args: &[&OsStr]) -> Output {
    let assay = assert_cmd::cargo::cargo_bin("assay");
    let mut path = vec![assay.parent().unwrap().to_path_buf()];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    Command::new("python3")
        .arg("-I")
        .args(args)
        .current_dir(examples().join(example))
        .env("PATH", env::join_paths(path).unwrap())
        .output()
        .unwrap()
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn shown_by(example: &str, args: &[&OsStr]) -> String {
    let run = run(example, args);
    let problem = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{problem}");
    String::from_utf8(run.stdout).unwrap()
}

/// The recorded Goose run in a new directory, with one file changed or removed.
fn changed_goose_run(file: &str, change: impl Fn(String) -> Option<String>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["goose-output.txt", "receipts.ndjson", "decisions.ndjson"] {
        let text =
            fs::read_to_string(examples().join("goose-code-mode/capture").join(name)).unwrap();
        if let Some(text) = if name == file {
            change(text)
        } else {
            Some(text)
        } {
            fs::write(dir.path().join(name), text).unwrap();
        }
    }
    dir
}

#[test]
fn a_goose_run_without_a_tool_call_gets_a_message() {
    for (file, left, message) in [
        ("receipts.ndjson", Some(""), "no tool call reached Assay"),
        ("receipts.ndjson", None, "no tool call reached Assay"),
        ("goose-output.txt", None, "goose-output.txt is missing"),
    ] {
        let dir = changed_goose_run(file, |_| left.map(str::to_owned));
        let run = run(
            "goose-code-mode",
            &["report.py".as_ref(), dir.path().as_ref()],
        );
        let problem = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(1));
        assert!(problem.contains(message), "{problem}");
        assert!(!problem.contains("Traceback"), "{problem}");
    }
}

#[test]
fn a_reused_script_id_keeps_both_results_and_names_no_script() {
    let dir = changed_goose_run("goose-output.txt", |text| {
        let turn: Vec<&str> = text.lines().filter(|l| l.contains("script_1")).collect();
        let again = turn.join("\n").replace("finished", "second");
        Some(format!("{text}{again}\n"))
    });
    let shown = shown_by(
        "goose-code-mode",
        &["report.py".as_ref(), dir.path().as_ref()],
    );
    assert_eq!(
        shown,
        "Goose showed for script_1: Result: \"finished\"\n\
         Goose showed for script_1: Result: \"second\"\n\
         request 0: add_note allow, script unknown (ambiguous)\n\
         request 1: add_note allow, script unknown (ambiguous), same request as 0\n"
    );
}

#[test]
fn a_script_that_failed_without_a_value_is_shown_as_such() {
    let dir = changed_goose_run("goose-output.txt", |text| {
        let (before, rest) = text.split_once("\"toolResult\":").unwrap();
        let tail = &rest[rest.find(",\"metadata\"").unwrap()..];
        Some(format!(
            "{before}\"toolResult\":{{\"status\":\"error\",\"value\":null}}}}]{}",
            tail
        ))
    });
    let shown = shown_by(
        "goose-code-mode",
        &["report.py".as_ref(), dir.path().as_ref()],
    );
    assert!(
        shown.starts_with("Goose showed for script_1: error\n"),
        "{shown}"
    );
}

#[test]
fn the_recorded_goose_run_shows_one_result_and_two_equal_requests() {
    assert_eq!(
        shown_by(
            "goose-code-mode",
            &["report.py".as_ref(), "capture".as_ref()]
        ),
        "Goose showed for script_1: Result: \"finished\"\n\
         request 0: add_note allow, script script_1\n\
         request 1: add_note allow, script script_1, same request as 0\n"
    );
}

#[test]
fn the_code_mode_replay_shows_what_its_readme_says() {
    let out = tempfile::tempdir().unwrap();
    let run = out.path().join("first-run");
    let args = [
        "replay.py".as_ref(),
        run.as_os_str(),
        "--correlate".as_ref(),
    ];
    let shown: Vec<String> = shown_by("code-mode-replay", &args)
        .lines()
        .map(|line| match line.strip_prefix("evt_") {
            // The event IDs are fixed, but they carry nothing the README states.
            Some(row) => row.split_once(' ').unwrap().1.to_owned(),
            None => line.to_owned(),
        })
        .collect();
    assert_eq!(
        shown,
        [
            "capture.tar package_verified matched",
            "changed.tar package_refused digest",
            "selection.tar package_verified not_requested",
            "selection.tar package_refused expectation_mismatch",
            "read_file allow E_TOOL_UNCONSTRAINED caller_asserted A equal_to=-",
            "write_file deny P_TOOL_NOT_ALLOWED caller_asserted B equal_to=-",
            "write_file deny P_TOOL_NOT_ALLOWED ambiguous - equal_to=1",
            "write_file deny P_TOOL_NOT_ALLOWED unlinked - equal_to=1",
        ]
    );
}
