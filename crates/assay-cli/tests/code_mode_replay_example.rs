//! `examples/code-mode-replay` states what each package and each decision shows. Run it as its
//! README does, so a change to the CLI cannot leave the example describing another result.
#![cfg(unix)]
use std::{env, path::Path, process::Command};

#[test]
fn the_code_mode_replay_shows_what_its_readme_says() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/code-mode-replay");
    let assay = assert_cmd::cargo::cargo_bin("assay");
    let mut path = vec![assay.parent().unwrap().to_path_buf()];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    let out = tempfile::tempdir().unwrap();
    let run = Command::new("python3")
        .args(["-I", "replay.py"])
        .arg(out.path().join("first-run"))
        .arg("--correlate")
        .current_dir(example)
        .env("PATH", env::join_paths(path).unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let shown: Vec<String> = String::from_utf8(run.stdout)
        .unwrap()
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
