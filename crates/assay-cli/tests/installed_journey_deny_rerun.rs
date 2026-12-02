//! The installed-release journey's `deny.py` driver, run exactly as the guide publishes it,
//! against the `assay-mcp-server` and `assay` built from this tree.
//!
//! `proxy-enforce` appends to an existing `--enforcement-decision-out` file, and the
//! privileged-action profile verifies exactly one decision. Running the driver a second time in
//! the same project directory therefore must not leave two runs' records behind: the guide's own
//! import and verify commands have to accept what a rerun leaves, as they accept a single run.

mod common;
use common::mcp_server::assay_mcp_server_bin;

#[allow(dead_code)]
#[path = "../../../tests/support/bounded_process.rs"]
mod bounded_process;

use bounded_process::{run_bounded, ProcessLimits};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

const GUIDE: &str = "docs/guides/installed-release-journey.md";
/// Where the released archive carries the example the guide points `EXAMPLE` at.
const EXAMPLE: &str =
    "packaging/agent-plugin/skills/assay-golden-path/assets/privileged-action-gate";
/// `deny.py` waits up to 30 s for the denied reply and 10 s for the proxy to exit.
const DRIVER_LIMITS: ProcessLimits = ProcessLimits::new(Duration::from_secs(60), 1 << 20, 1 << 20);
const CLI_LIMITS: ProcessLimits = ProcessLimits::new(Duration::from_secs(30), 1 << 20, 1 << 20);

fn workspace_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("assay-cli must live two components below the workspace root");
    assert!(
        root.join("Cargo.toml").is_file(),
        "no workspace root at {}",
        root.display()
    );
    root.to_path_buf()
}

/// The body of the one fence published under `<!-- assay-route: <name> -->`.
fn route(guide: &str, name: &str) -> String {
    let marker = format!("<!-- assay-route: {name} -->\n");
    assert_eq!(
        guide.matches(&marker).count(),
        1,
        "route {name} must be published exactly once"
    );
    let after = &guide[guide.find(&marker).unwrap() + marker.len()..];
    let (opening, body) = after.split_once('\n').expect("route fence has a body");
    assert!(opening.starts_with("```"), "route {name} must open a fence");
    let close = body.find("\n```").expect("route fence is closed");
    body[..=close].to_string()
}

/// A one-line published `assay` command, as arguments for the binary under test.
fn published_assay_args(guide: &str, name: &str) -> Vec<String> {
    let body = route(guide, name);
    let line = body.trim();
    assert!(!line.contains('\n'), "route {name} must be one command");
    let mut argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    assert_eq!(argv.remove(0), "assay", "route {name} must invoke assay");
    argv
}

fn python() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}

fn run(mut command: Command, limits: ProcessLimits, context: &str) -> Output {
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("ASSAY_")
        {
            command.env_remove(name);
        }
    }
    command
        .env("NO_COLOR", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    let output =
        run_bounded(command, b"", limits, context).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        output.status.success(),
        "{context} failed with {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Run the published driver `runs` times in one fresh project directory, then the guide's import
/// and verify commands, and return the verify report.
fn journey(runs: usize) -> Value {
    let root = workspace_root();
    let guide =
        std::fs::read_to_string(root.join(GUIDE)).expect("read the installed-release guide");
    let project = tempfile::tempdir().expect("project directory");
    std::fs::write(project.path().join("deny.py"), route(&guide, "deny-python"))
        .expect("save deny.py");
    let server = assay_mcp_server_bin();
    let example = root.join(EXAMPLE);
    for run_number in 1..=runs {
        let mut driver = Command::new(python());
        driver
            .current_dir(project.path())
            .arg("deny.py")
            .arg(&server)
            .arg(&example);
        run(driver, DRIVER_LIMITS, &format!("deny.py run {run_number}"));
    }
    for name in ["cli-import", "cli-verify"] {
        let mut assay = Command::new(env!("CARGO_BIN_EXE_assay"));
        assay
            .current_dir(project.path())
            .args(published_assay_args(&guide, name));
        let output = run(assay, CLI_LIMITS, name);
        if name == "cli-verify" {
            return serde_json::from_slice(&output.stdout).expect("verify prints a JSON report");
        }
    }
    unreachable!("cli-verify returns the report")
}

fn assert_verifies(report: &Value, context: &str) {
    assert_eq!(report["bundle_integrity"], "pass", "{context}: {report}");
    assert_eq!(report["verdict"], "valid", "{context}: {report}");
}

/// Control: one run of the published driver yields a bundle the published verify accepts, so a
/// failure of the rerun test below is about the rerun, not about this harness.
#[test]
fn one_run_of_the_published_deny_driver_verifies() {
    assert_verifies(&journey(1), "one run");
}

#[test]
fn rerunning_the_published_deny_driver_still_verifies() {
    assert_verifies(&journey(2), "two runs in one project directory");
}
