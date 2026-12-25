//! `assay sandbox` starts one program and does not report what that program does to files or which
//! programs it starts. The bundle has to say so: an empty list next to `observed` would read as
//! "looked, and nothing happened".
#![cfg(unix)]

use assay_evidence::bundle::BundleReader;
use assay_evidence::{
    CodingAgentClaimKind, CodingAgentCoverageState, CodingAgentEvidencePayload,
    CodingAgentGateDecision, CODING_AGENT_EVIDENCE_EVENT_TYPE,
};
use assert_cmd::Command;
use serde_json::{json, Value};
use std::fs;
use tempfile::TempDir;

/// Runs a command that writes a file and starts two other programs. Returns the pack of the bundle and
/// the payloads of its program events.
fn a_run_that_writes_a_file() -> (CodingAgentEvidencePayload, Vec<Value>) {
    let dir = TempDir::new().unwrap();
    let bundle = dir.path().join("b.tar.gz");
    let run = Command::new(env!("CARGO_BIN_EXE_assay"))
        .current_dir(dir.path())
        .args(["sandbox", "--profile"])
        .arg(dir.path().join("p.yaml"))
        .arg("--bundle")
        .arg(&bundle)
        .args([
            "--",
            "/bin/sh",
            "-c",
            "/bin/echo from-the-file > \"$TMPDIR/written\" && /bin/cat \"$TMPDIR/written\"",
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    // The output comes from the file, so the run wrote it.
    assert_eq!(String::from_utf8_lossy(&run.stdout), "from-the-file\n");

    let events = BundleReader::open(fs::File::open(&bundle).unwrap())
        .unwrap()
        .events_vec()
        .unwrap();
    let pack = events
        .iter()
        .find(|event| event.type_ == CODING_AGENT_EVIDENCE_EVENT_TYPE)
        .expect("the pack");
    let programs = events
        .iter()
        .filter(|event| event.type_ == "assay.sandbox.exec")
        .map(|event| event.payload.clone())
        .collect();
    (
        serde_json::from_value(pack.payload.clone()).unwrap(),
        programs,
    )
}

#[test]
fn a_run_that_writes_a_file_does_not_support_the_claim_that_no_file_changed() {
    let (pack, _) = a_run_that_writes_a_file();
    assert!(pack.observed_effects.files_changed.is_empty());
    assert_eq!(pack.coverage.files, CodingAgentCoverageState::Absent);
    for kind in [
        CodingAgentClaimKind::BoundedNegative,
        CodingAgentClaimKind::ExhaustiveSet,
        CodingAgentClaimKind::PositiveExistence,
    ] {
        let files = pack.coverage_report(kind).files;
        assert_eq!(files.decision, CodingAgentGateDecision::Blocked, "{kind:?}");
    }
}

#[test]
fn a_run_names_the_program_it_started_and_not_a_complete_list() {
    let (pack, programs) = a_run_that_writes_a_file();
    assert_eq!(programs, [json!({"argv0": "/bin/sh", "hits": 1})]);
    assert_eq!(pack.observed_effects.commands_executed, ["/bin/sh"]);
    assert_eq!(pack.coverage.commands, CodingAgentCoverageState::Partial);
    for (kind, decision) in [
        (
            CodingAgentClaimKind::PositiveExistence,
            CodingAgentGateDecision::Allowed,
        ),
        (
            CodingAgentClaimKind::ExhaustiveSet,
            CodingAgentGateDecision::Degraded,
        ),
        (
            CodingAgentClaimKind::BoundedNegative,
            CodingAgentGateDecision::Blocked,
        ),
    ] {
        let commands = pack.coverage_report(kind).commands;
        assert_eq!(commands.decision, decision, "{kind:?}");
    }
}

#[test]
fn a_dry_run_says_that_it_does_not_report_violations() {
    let dir = TempDir::new().unwrap();
    let policy = "fs:\n  allow: [\"/nowhere\"]\n  deny: []\nnet:\n  allow: []\n  deny: [\"*:*\"]\n";
    fs::write(dir.path().join("policy.yaml"), policy).unwrap();
    let run = |quiet: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_assay"))
            .current_dir(dir.path())
            .args(["sandbox", "--dry-run", "--policy", "policy.yaml"])
            .args(["--profile", "p.yaml"])
            .args(quiet)
            .args(["--", "/bin/sh", "-c", "echo x > outside-the-policy"])
            .output()
            .unwrap()
    };
    let note = "this run does not report what the policy would block";
    let normal = run(&[]);
    assert!(dir.path().join("outside-the-policy").exists());
    // Exit code 0 although the policy does not allow the write: the reason has to be on stderr.
    assert_eq!(normal.status.code(), Some(0));
    let stderr = String::from_utf8(normal.stderr).unwrap();
    assert!(stderr.contains(note), "{stderr}");

    let quiet = run(&["--quiet"]);
    assert_eq!(quiet.status.code(), Some(0));
    assert!(!String::from_utf8(quiet.stderr).unwrap().contains(note));

    // The help text promised a log of those actions and exit code 4.
    let help = Command::new(env!("CARGO_BIN_EXE_assay"))
        .args(["sandbox", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        help.contains("does not report what the policy would block"),
        "{help}"
    );
}
