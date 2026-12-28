use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn cli(dir: &Path, args: &[&str], code: i32) -> (String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_assay"))
        .current_dir(dir)
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
    (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn first_screen_offers_real_entry_points() {
    let dir = tempdir().unwrap();
    for help in [cli(dir.path(), &["--help"], 0).0, cli(dir.path(), &[], 2).1] {
        let intro = help.split_once("Commands:").unwrap().0;
        for cmd in [
            "assay demo",
            "assay init --preset dev --hello-trace",
            "assay mcp wrap --help",
        ] {
            assert!(intro.contains(cmd), "{intro}");
        }
    }
}

#[test]
fn doctor_scopes_platform_status_to_the_sandbox() {
    let dir = tempdir().unwrap();
    let text = cli(dir.path(), &["doctor"], 0).0;
    assert!(text.contains("Sandbox status:") && text.contains("assay mcp preflight"));
}

#[test]
fn validate_points_to_init_output_only_for_a_missing_default_in_text() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    cli(dir, &["init", "--preset", "dev", "--hello-trace"], 0);
    let hint = "assay validate --config eval.yaml";
    assert!(cli(dir, &["validate"], 2).1.contains(hint));
    cli(dir, &["validate", "--config", "eval.yaml"], 0);
    for args in [
        ["validate", "--format", "json"],
        ["validate", "--format", "sarif"],
        ["validate", "--config", "missing.yaml"],
    ] {
        let (out, err) = cli(dir, &args, 2);
        assert!(!out.contains(hint) && !err.contains(hint));
    }
    std::fs::write(dir.join("assay.yaml"), "[").unwrap();
    assert!(!cli(dir, &["validate"], 2).1.contains(hint));
}

#[test]
fn wrap_suggests_policy_without_switching_files() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    cli(dir, &["init", "--preset", "dev", "--hello-trace"], 0);
    let hint = "--policy policy.yaml";
    assert!(cli(dir, &["mcp", "wrap", "--", "unused"], 2)
        .1
        .contains(hint));
    assert!(!cli(
        dir,
        &["mcp", "wrap", "--policy", "missing.yaml", "--", "unused"],
        2
    )
    .1
    .contains(hint));
}

#[test]
fn missing_trace_explains_how_to_provide_one() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    cli(dir, &["init", "--preset", "dev", "--hello-trace"], 0);
    let (_, err) = cli(dir, &["run"], 2);
    assert!(
        err.contains("1. For the starter example, add --trace-file traces/hello.jsonl"),
        "{err}"
    );
    assert!(!err.contains("classifier_code"));
    cli(dir, &["run", "--trace-file", "traces/hello.jsonl"], 0);
    std::fs::remove_file(dir.join("traces/hello.jsonl")).unwrap();
    let (_, missing) = cli(dir, &["run"], 2);
    assert!(!missing.contains("traces/hello.jsonl"));
    assert!(missing.contains("assay init --preset dev --hello-trace"));
}
