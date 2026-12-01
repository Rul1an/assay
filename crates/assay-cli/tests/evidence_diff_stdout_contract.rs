//! `assay evidence diff` must qualify comparison scope on the output that invites over-read (#2445)
//! and must not report a clean result when the retained events differ outside the subject
//! projections (#3037).
//!
//! The subject sets are over retained verified `.net` / `.fs` / `.process` subjects; the retained
//! events themselves are compared by verified content id, with `run_root` as the whole-record
//! witness. Session-finding `extent` does not license absences. This contract pins the CLI surface:
//! one human sentence on stderr before any sets, the equal / differs line, and additive JSON. It
//! does not change verification or exit codes.

use assay_evidence::bundle::BundleWriter;
use assay_evidence::sanitize::sanitize_terminal_line;
use assay_evidence::types::{EvidenceEvent, ProducerMeta};
use assert_cmd::Command;
use chrono::{TimeZone, Utc};
use serde_json::Value;
use std::path::Path;
use tempfile::tempdir;

const SCOPE_SENTENCE: &str =
    "Comparison scope: retained verified events. Absence and completeness are not established.";
const EQUAL_LINE: &str =
    "No differences in retained verified events by content id: run_root equal.";
/// The layer outside `run_root`: compared by value, never presented as authenticated.
const OUTSIDE_EQUAL: &str = "Outside run_root (compared by value, not authenticated): \
     no compared field differs; run identity and event time not compared.";
const DIFFERS_PREFIX: &str = "Retained verified events differ: run_root differs;";

fn write_bundle(path: &Path, run_id: &str, include_config: bool) {
    write_bundle_with_decision(path, run_id, include_config, None);
}

fn write_bundle_with_event_type(path: &Path, run_id: &str, event_type: &str) {
    let mut events = Vec::new();

    let mut started = EvidenceEvent::new(
        "assay.profile.started",
        "urn:assay:test",
        run_id,
        0,
        serde_json::json!({"name": "diff-scope"}),
    );
    started.time = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
    events.push(started);

    let mut custom = EvidenceEvent::new(
        event_type,
        "urn:assay:test",
        run_id,
        1,
        serde_json::json!({"hostile": true}),
    );
    custom.time = Utc.timestamp_opt(1_700_000_001, 0).unwrap();
    events.push(custom);

    let mut file = std::fs::File::create(path).expect("create bundle");
    let mut writer = BundleWriter::new(&mut file);
    for event in events {
        writer.add_event(event);
    }
    writer.finish().expect("finish bundle");
}

/// `decision` adds an `assay.policy.decision` event whose payload no subject projection reads.
fn write_bundle_with_decision(
    path: &Path,
    run_id: &str,
    include_config: bool,
    decision: Option<&str>,
) {
    let mut events = Vec::new();

    let mut started = EvidenceEvent::new(
        "assay.profile.started",
        "urn:assay:test",
        run_id,
        0,
        serde_json::json!({"name": "diff-scope"}),
    );
    started.time = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
    events.push(started);

    let mut net = EvidenceEvent::new(
        "assay.net.connect",
        "urn:assay:test",
        run_id,
        1,
        serde_json::json!({"host": "api.example.com"}),
    );
    net.time = Utc.timestamp_opt(1_700_000_001, 0).unwrap();
    net = net.with_subject("api.example.com:443");
    events.push(net);

    if include_config {
        let mut fs = EvidenceEvent::new(
            "assay.fs.access",
            "urn:assay:test",
            run_id,
            2,
            serde_json::json!({"path": "/etc/config"}),
        );
        fs.time = Utc.timestamp_opt(1_700_000_002, 0).unwrap();
        fs = fs.with_subject("/etc/config");
        events.push(fs);
    }

    if let Some(decision) = decision {
        let mut policy = EvidenceEvent::new(
            "assay.policy.decision",
            "urn:assay:test",
            run_id,
            events.len() as u64,
            serde_json::json!({"tool": "write_file", "decision": decision}),
        );
        policy.time = Utc.timestamp_opt(1_700_000_003, 0).unwrap();
        events.push(policy);
    }

    let mut file = std::fs::File::create(path).expect("create bundle");
    let mut writer = BundleWriter::new(&mut file);
    for event in events {
        writer.add_event(event);
    }
    writer.finish().expect("finish bundle");
}

fn run_diff(baseline: &Path, candidate: &Path, format: &str) -> assert_cmd::assert::Assert {
    Command::cargo_bin("assay")
        .expect("assay binary")
        .args([
            "evidence",
            "diff",
            baseline.to_str().expect("utf8 baseline"),
            candidate.to_str().expect("utf8 candidate"),
            "--format",
            format,
        ])
        .assert()
}

fn scope_appears_before(haystack: &str, later: &str) {
    let scope_at = haystack
        .find(SCOPE_SENTENCE)
        .unwrap_or_else(|| panic!("stderr must contain the exact scope sentence:\n{haystack}"));
    let later_at = haystack
        .find(later)
        .unwrap_or_else(|| panic!("stderr must contain {later:?}:\n{haystack}"));
    assert!(
        scope_at < later_at,
        "scope sentence must appear before {later:?}"
    );
}

fn assert_no_extent_license(value: &Value, path: &str) {
    match value {
        Value::Object(map) => {
            assert!(
                !map.contains_key("extent"),
                "{path} must not introduce an extent license key"
            );
            for (key, child) in map {
                assert_no_extent_license(child, &format!("{path}.{key}"));
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                assert_no_extent_license(child, &format!("{path}[{index}]"));
            }
        }
        _ => {}
    }
}

#[test]
fn empty_human_diff_prints_scope_before_no_differences_found() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.tar.gz");
    let candidate = dir.path().join("candidate.tar.gz");
    write_bundle(&baseline, "run_base", true);
    write_bundle(&candidate, "run_cand", true);

    let output = run_diff(&baseline, &candidate, "human")
        .success()
        .get_output()
        .clone();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    scope_appears_before(&stderr, EQUAL_LINE);
    assert!(
        !stderr.contains("No differences found."),
        "the unqualified clean line must not be printed:\n{stderr}"
    );
    // Two honest runs differ in run id and time; neither is reported, and the equal line closes.
    let outside_at = stderr
        .find(OUTSIDE_EQUAL)
        .unwrap_or_else(|| panic!("the outside-run_root sentence is missing:\n{stderr}"));
    assert!(outside_at < stderr.find(EQUAL_LINE).unwrap(), "{stderr}");
    assert!(stderr.trim_end().ends_with(EQUAL_LINE), "{stderr}");
}

/// Same content, different envelope: the producer, source and privacy flag differ, and so do the
/// run id and the time, which honest runs always do. `run_root` is equal, because none of these
/// is bound; the diff must still name what differs, and only that.
fn write_envelope_pair(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let write =
        |path: &Path, run_id: &str, producer: &ProducerMeta, source: &str, pii: bool, at: i64| {
            let mut file = std::fs::File::create(path).expect("create bundle");
            let mut writer = BundleWriter::new(&mut file);
            for seq in 0..2u64 {
                let event = EvidenceEvent::new(
                    "assay.profile.started",
                    source,
                    run_id,
                    seq,
                    serde_json::json!({"step": seq}),
                )
                .with_producer(producer)
                .with_privacy(pii, false)
                .with_time(Utc.timestamp_opt(at + seq as i64, 0).unwrap());
                writer.add_event(event);
            }
            writer.finish().expect("finish bundle");
        };
    let baseline = dir.join("baseline.tar.gz");
    let candidate = dir.join("candidate.tar.gz");
    write(
        &baseline,
        "run_base",
        &ProducerMeta::new("assay-test", "1.0.0"),
        "urn:assay:test",
        false,
        1_700_000_000,
    );
    write(
        &candidate,
        "run_cand",
        &ProducerMeta::new("someone-else", "9.9.9"),
        "urn:assay:elsewhere",
        true,
        1_800_000_000,
    );
    (baseline, candidate)
}

const OUTSIDE_DIFFERS: &str = "Outside run_root (compared by value, not authenticated): \
     manifest producer, assaypii, assayproducer, assayproducerversion, source differ; \
     run identity and event time not compared.";

#[test]
fn envelope_and_producer_differences_are_named_outside_run_root() {
    let dir = tempdir().expect("tempdir");
    let (baseline, candidate) = write_envelope_pair(dir.path());
    let output = run_diff(&baseline, &candidate, "human")
        .success()
        .get_output()
        .clone();
    assert_eq!(
        output.status.code(),
        Some(0),
        "values outside run_root are not a verdict"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let outside_at = stderr
        .find(OUTSIDE_DIFFERS)
        .unwrap_or_else(|| panic!("the differing fields are not named:\n{stderr}"));
    assert!(
        outside_at < stderr.find(EQUAL_LINE).expect("equal line"),
        "{stderr}"
    );
    assert!(stderr.trim_end().ends_with(EQUAL_LINE), "{stderr}");

    let json = run_diff(&baseline, &candidate, "json")
        .success()
        .get_output()
        .stdout
        .clone();
    let doc: Value = serde_json::from_slice(&json).expect("json");
    assert_eq!(
        doc["outside_run_root"]["differing"],
        serde_json::json!([
            "manifest producer",
            "assaypii",
            "assayproducer",
            "assayproducerversion",
            "source"
        ]),
        "{doc}"
    );
}

fn write_decision_pair(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let baseline = dir.join("baseline.tar.gz");
    let candidate = dir.join("candidate.tar.gz");
    write_bundle_with_decision(&baseline, "run_base", true, Some("allow"));
    write_bundle_with_decision(&candidate, "run_cand", true, Some("deny"));
    (baseline, candidate)
}

fn assert_differs_surfaced(stderr: &str, run_root_a: &str, run_root_b: &str) {
    assert!(
        !stderr.contains("No differences found.") && !stderr.contains(EQUAL_LINE),
        "equal projections with differing run_root must not read as clean:\n{stderr}"
    );
    assert!(
        stderr.contains(run_root_a) && stderr.contains(run_root_b),
        "both run_roots must be printed:\n{stderr}"
    );
    assert!(
        stderr.contains(DIFFERS_PREFIX),
        "the differs line must be printed:\n{stderr}"
    );
    assert!(
        stderr.contains("assay.policy.decision"),
        "the differing event must be named by type:\n{stderr}"
    );
    scope_appears_before(stderr, DIFFERS_PREFIX);
}

fn run_roots(baseline: &Path, candidate: &Path) -> (String, String) {
    let output = run_diff(baseline, candidate, "json")
        .success()
        .get_output()
        .clone();
    let report: Value = serde_json::from_slice(&output.stdout).expect("json");
    let a = report["baseline"]["run_root"].as_str().expect("run_root a");
    let b = report["candidate"]["run_root"]
        .as_str()
        .expect("run_root b");
    assert_ne!(a, b, "fixture must differ in run_root");
    (a.to_string(), b.to_string())
}

#[test]
fn equal_projections_differing_run_root_human_is_not_clean() {
    let dir = tempdir().expect("tempdir");
    let (baseline, candidate) = write_decision_pair(dir.path());
    let (root_a, root_b) = run_roots(&baseline, &candidate);

    let output = run_diff(&baseline, &candidate, "human")
        .success()
        .get_output()
        .clone();
    assert_eq!(
        output.status.code(),
        Some(0),
        "exit code contract is unchanged"
    );
    assert_differs_surfaced(&String::from_utf8_lossy(&output.stderr), &root_a, &root_b);
}

#[test]
fn equal_projections_differing_run_root_json_carries_the_comparison() {
    let dir = tempdir().expect("tempdir");
    let (baseline, candidate) = write_decision_pair(dir.path());

    let output = run_diff(&baseline, &candidate, "json")
        .success()
        .get_output()
        .clone();
    let report: Value = serde_json::from_slice(&output.stdout).expect("json");
    let events = &report["retained_events"];
    assert_eq!(events["run_root_equal"], Value::Bool(false));
    assert_eq!(events["added"].as_array().map(Vec::len), Some(1));
    assert_eq!(events["removed"].as_array().map(Vec::len), Some(1));
    assert_eq!(events["added"][0]["type"], "assay.policy.decision");
    assert_eq!(events["removed"][0]["type"], "assay.policy.decision");
    assert_eq!(
        report["comparison_scope"]["basis"],
        "retained_verified_events"
    );
    assert_no_extent_license(&report, "$");
}

#[test]
fn equal_projections_differing_run_root_baseline_dir_is_not_clean() {
    let dir = tempdir().expect("tempdir");
    let baselines = dir.path().join("baselines");
    std::fs::create_dir_all(&baselines).expect("baseline dir");
    write_bundle_with_decision(
        &baselines.join("base.tar.gz"),
        "run_base",
        true,
        Some("allow"),
    );
    let candidate = dir.path().join("candidate.tar.gz");
    write_bundle_with_decision(&candidate, "run_cand", true, Some("deny"));
    let (root_a, root_b) = run_roots(&baselines.join("base.tar.gz"), &candidate);

    let output = Command::cargo_bin("assay")
        .expect("assay binary")
        .args([
            "evidence",
            "diff",
            candidate.to_str().expect("utf8 candidate"),
            "--baseline-dir",
            baselines.to_str().expect("utf8 dir"),
            "--key",
            "base",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_differs_surfaced(&String::from_utf8_lossy(&output.stderr), &root_a, &root_b);
}

#[test]
fn removed_config_human_diff_prints_scope_before_the_removed_path() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.tar.gz");
    let candidate = dir.path().join("candidate.tar.gz");
    write_bundle(&baseline, "run_base", true);
    write_bundle(&candidate, "run_cand", false);

    let output = run_diff(&baseline, &candidate, "human")
        .success()
        .get_output()
        .clone();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("  - /etc/config"),
        "removed path must still be reported:\n{stderr}"
    );
    scope_appears_before(&stderr, "  - /etc/config");
}

#[test]
fn json_diff_publishes_comparison_scope_and_keeps_report_fields() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.tar.gz");
    let candidate = dir.path().join("candidate.tar.gz");
    write_bundle(&baseline, "run_base", true);
    write_bundle(&candidate, "run_cand", false);

    let output = run_diff(&baseline, &candidate, "json")
        .success()
        .get_output()
        .clone();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout utf8");
    let report: Value = serde_json::from_str(&stdout).expect("stdout is one JSON document");

    assert_eq!(
        report["comparison_scope"],
        serde_json::json!({
            "basis": "retained_verified_events",
            "absence_completeness": "not_established"
        })
    );
    assert!(
        report.get("baseline").is_some(),
        "existing baseline field must stay top-level"
    );
    assert!(
        report.get("candidate").is_some(),
        "existing candidate field must stay top-level"
    );
    assert!(
        report.get("filesystem").is_some(),
        "existing filesystem field must stay top-level"
    );
    assert_eq!(
        report["comparison_scope"]["absence_completeness"],
        "not_established"
    );
    assert_no_extent_license(&report, "$");
}

#[test]
fn hostile_event_type_human_diff_sanitizes_terminal_output() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.tar.gz");
    let candidate = dir.path().join("candidate.tar.gz");
    // The newline is followed by the sentence the report itself prints for an equal comparison.
    let hostile_type = format!("assay.hostile.\x1b[31mcolor\x01\n{EQUAL_LINE}");
    let hostile_type = hostile_type.as_str();

    write_bundle(&baseline, "run_base", true);
    write_bundle_with_event_type(&candidate, "run_cand", hostile_type);

    // Control: the same comparison with a harmless type, to fix the number of lines.
    let plain = dir.path().join("plain.tar.gz");
    write_bundle_with_event_type(&plain, "run_cand", "assay.hostile.plain");
    let plain_output = run_diff(&baseline, &plain, "human")
        .success()
        .get_output()
        .clone();
    let plain_lines = String::from_utf8_lossy(&plain_output.stderr)
        .lines()
        .count();

    let output = run_diff(&baseline, &candidate, "human")
        .success()
        .get_output()
        .clone();
    assert_eq!(output.status.code(), Some(0));

    assert!(
        !output.stderr.contains(&0x1b),
        "human diff output on stderr must not contain raw ESC byte (0x1b)"
    );
    assert!(
        !output.stdout.contains(&0x1b),
        "human diff output on stdout must not contain raw ESC byte (0x1b)"
    );

    for (idx, &byte) in output.stderr.iter().enumerate() {
        if byte < 0x20 {
            assert_eq!(
                byte, b'\n',
                "stderr byte at index {idx} ({byte:#04x}) is a raw control byte other than newline"
            );
        } else {
            assert_ne!(
                byte, 0x7f,
                "stderr byte at index {idx} is a DEL control byte (0x7f)"
            );
        }
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    // A field stays on its line: it adds no line to the report and cannot write the verdict.
    assert_eq!(
        stderr.lines().count(),
        plain_lines,
        "an event type must not add lines to the report:\n{stderr}"
    );
    assert!(
        !stderr.lines().any(|line| line == EQUAL_LINE),
        "the bundle wrote the report's own 'equal' line:\n{stderr}"
    );
    let expected_sanitized = sanitize_terminal_line(hostile_type, 200);
    assert!(
        stderr.contains(&expected_sanitized),
        "stderr must contain sanitized rendering ({expected_sanitized:?}):\n{stderr}"
    );
    assert!(
        stderr.contains('\u{FFFD}'),
        "stderr must contain the replacement character U+FFFD:\n{stderr}"
    );
    scope_appears_before(&stderr, DIFFERS_PREFIX);
}

/// Equal claims outside `run_root` still publish the layer: `outside_run_root` is present with an
/// empty list, never omitted, so a consumer can tell "compared, none differ" from "not compared".
#[test]
fn equal_pair_json_publishes_an_empty_outside_layer() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.tar.gz");
    let candidate = dir.path().join("candidate.tar.gz");
    write_bundle(&baseline, "run_base", true);
    write_bundle(&candidate, "run_cand", true);
    let json = run_diff(&baseline, &candidate, "json")
        .success()
        .get_output()
        .stdout
        .clone();
    let doc: Value = serde_json::from_slice(&json).expect("json");
    assert_eq!(
        doc["outside_run_root"],
        serde_json::json!({"differing": []}),
        "{doc}"
    );
}

/// The same content can repeat under one content id. A value that differs only on a later copy
/// must still be named; comparing the first occurrence alone would hide it. The writer requires
/// one source per bundle, so the varying value here is the per-event privacy flag.
#[test]
fn a_difference_on_a_repeated_content_id_is_not_hidden() {
    let dir = tempdir().expect("tempdir");
    let write = |path: &Path, pii: [bool; 2]| {
        let mut file = std::fs::File::create(path).expect("create bundle");
        let mut writer = BundleWriter::new(&mut file);
        for (seq, pii) in pii.iter().enumerate() {
            let event = EvidenceEvent::new(
                "assay.profile.started",
                "urn:assay:test",
                "run_repeat",
                seq as u64,
                serde_json::json!({"same": "payload"}),
            )
            .with_privacy(*pii, false)
            .with_time(Utc.timestamp_opt(1_700_000_000, 0).unwrap());
            writer.add_event(event);
        }
        writer.finish().expect("finish bundle");
    };
    // The difference on the later copy and on the first: neither end of the occurrences may be
    // the only one read.
    for (label, candidate_pii) in [("later copy", [false, true]), ("first copy", [true, false])] {
        let baseline = dir.path().join(format!("baseline-{label}.tar.gz"));
        let candidate = dir.path().join(format!("candidate-{label}.tar.gz"));
        write(&baseline, [false, false]);
        write(&candidate, candidate_pii);
        let output = run_diff(&baseline, &candidate, "human")
            .success()
            .get_output()
            .clone();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(
                "No differences in retained verified events by content id: run_root equal."
            ),
            "{label}: both bundles hold the same content twice: {stderr}"
        );
        assert!(
            stderr.contains(
                "Outside run_root (compared by value, not authenticated): assaypii differ; \
                 run identity and event time not compared."
            ),
            "{label}: {stderr}"
        );
    }
}
