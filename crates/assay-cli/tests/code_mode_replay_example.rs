//! The Code Mode examples state what each package, request and decision shows. Run them as their
//! READMEs do, so a change to the CLI cannot leave an example describing another result.
#![cfg(unix)]
use std::{env, ffi::OsStr, path::Path, process::Command};

fn shown_by(example: &str, args: &[&OsStr]) -> String {
    let assay = assert_cmd::cargo::cargo_bin("assay");
    let mut path = vec![assay.parent().unwrap().to_path_buf()];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    let run = Command::new("python3")
        .arg("-I")
        .args(args)
        .current_dir(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(example),
        )
        .env("PATH", env::join_paths(path).unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout).unwrap()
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
