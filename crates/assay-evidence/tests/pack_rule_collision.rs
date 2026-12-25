//! Two packs with the same name and version can hold the same rule. ADR-013, ADR-016 and
//! SPEC-Pack-Engine-v1 settle which definition counts: a compliance pack refuses, and for the other
//! kinds the last pack wins. Up to 9.1.0 the first definition ran, and SARIF described its finding
//! with the text of the last one.
//!
//! So every test here reads the finding and its SARIF description, and both come from one definition.

use assay_evidence::lint::engine::{lint_bundle_with_options, LintOptions, LintReportWithPacks};
use assay_evidence::lint::packs::loader::{load_pack_from_file, LoadedPack};
use assay_evidence::lint::sarif::{to_sarif_with_options, SarifOptions};
use assay_evidence::lint::Severity;
use assay_evidence::{BundleWriter, EvidenceEvent, VerifyLimits};
use serde_json::json;
use std::io::Cursor;

/// `demo@1.0.0` with a rule per `(id, severity)`, which this bundle breaks. `from` ends up in the
/// description, so a reader can tell the definitions apart.
fn pack(from: &str, kind: &str, rules: &[(&str, &str)]) -> LoadedPack {
    named_pack("demo", from, kind, rules)
}

fn named_pack(name: &str, from: &str, kind: &str, rules: &[(&str, &str)]) -> LoadedPack {
    let rules: Vec<_> = rules
        .iter()
        .map(|(id, severity)| {
            json!({
                "id": id,
                "severity": severity,
                "description": format!("{id} from {from}"),
                "check": { "type": "event_count", "min": 100 }
            })
        })
        .collect();
    let yaml = json!({
        "name": name,
        "version": "1.0.0",
        "kind": kind,
        "description": from,
        "author": "test",
        "license": "Apache-2.0",
        "disclaimer": "test",
        "requires": { "assay_min_version": ">=0.0.0" },
        "rules": rules
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pack.yaml");
    std::fs::write(&file, yaml.to_string()).expect("write pack");
    load_pack_from_file(&file).expect("load pack")
}

fn lint(packs: Vec<LoadedPack>) -> anyhow::Result<LintReportWithPacks> {
    let mut bundle = Vec::new();
    let mut writer = BundleWriter::new(&mut bundle);
    let event = EvidenceEvent::new("assay.test.lint", "urn:assay:test", "run", 0, json!({}));
    writer.add_event(event);
    writer.finish().expect("finish bundle");
    let options = LintOptions {
        packs,
        ..Default::default()
    };
    lint_bundle_with_options(Cursor::new(bundle), VerifyLimits::default(), options)
}

/// `(rule, severity of the finding, description in SARIF)`, in the order of the report.
fn findings(packs: Vec<LoadedPack>) -> Vec<(String, Severity, String)> {
    let result = lint(packs).expect("lint");
    #[allow(deprecated)]
    let options = SarifOptions {
        pack_meta: result.pack_meta.clone(),
        bundle_path: None,
        working_directory: None,
    };
    let sarif = to_sarif_with_options(&result.report, options);
    let descriptors = sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .expect("rules");
    let pack_findings = result.report.findings.iter();
    pack_findings
        .filter(|finding| finding.rule_id.contains('@'))
        .map(|finding| {
            let described: Vec<_> = descriptors
                .iter()
                .filter(|rule| rule["id"] == finding.rule_id.as_str())
                .collect();
            assert_eq!(described.len(), 1, "one description of {}", finding.rule_id);
            let text = described[0]["shortDescription"]["text"].as_str();
            (
                finding.rule_id.clone(),
                finding.severity,
                text.expect("a description").to_owned(),
            )
        })
        .collect()
}

fn found(id: &str, severity: Severity, from: &str) -> (String, Severity, String) {
    (
        format!("demo@1.0.0:{id}"),
        severity,
        format!("{id} from {from}"),
    )
}

#[test]
fn the_last_definition_of_a_rule_runs_and_is_described() {
    let strict = || pack("strict", "security", &[("R-1", "error")]);
    let lenient = || pack("lenient", "quality", &[("R-1", "warning")]);

    // Control: each definition is told apart when it is the only one.
    assert_eq!(
        findings(vec![strict()]),
        [found("R-1", Severity::Error, "strict")]
    );
    assert_eq!(
        findings(vec![lenient()]),
        [found("R-1", Severity::Warn, "lenient")]
    );

    assert_eq!(
        findings(vec![strict(), lenient()]),
        [found("R-1", Severity::Warn, "lenient")]
    );
    assert_eq!(
        findings(vec![lenient(), strict()]),
        [found("R-1", Severity::Error, "strict")]
    );
    assert_eq!(
        findings(vec![strict(), lenient(), strict()]),
        [found("R-1", Severity::Error, "strict")]
    );
}

/// A pack that is named twice is one pack. It keeps its first place: the order of the findings decides
/// which of them `--max-results` leaves out.
#[test]
fn a_pack_that_is_named_twice_keeps_its_place() {
    let demo = || pack("demo", "security", &[("R-1", "error")]);
    let other = || named_pack("other", "other", "security", &[("R-1", "error")]);
    let order = |packs| -> Vec<String> { findings(packs).into_iter().map(|(id, ..)| id).collect() };

    // Control: the order of the packs is the order of the findings.
    let demo_first = ["demo@1.0.0:R-1", "other@1.0.0:R-1"];
    assert_eq!(order(vec![demo(), other()]), demo_first);
    assert_eq!(
        order(vec![other(), demo()]),
        ["other@1.0.0:R-1", "demo@1.0.0:R-1"]
    );

    assert_eq!(order(vec![demo(), other(), demo()]), demo_first);
}

#[test]
fn a_rule_that_the_last_pack_does_not_hold_still_runs() {
    let base = pack(
        "base",
        "security",
        &[("R-1", "warning"), ("R-2", "warning")],
    );
    let own = pack("own", "security", &[("R-2", "error"), ("R-3", "error")]);
    let mut all = findings(vec![base, own]);
    all.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        all,
        [
            found("R-1", Severity::Warn, "base"),
            found("R-2", Severity::Error, "own"),
            found("R-3", Severity::Error, "own"),
        ]
    );
}

#[test]
fn a_compliance_pack_still_refuses_a_second_definition() {
    for (first, second) in [
        ("compliance", "security"),
        ("security", "compliance"),
        ("compliance", "compliance"),
    ] {
        let packs = vec![
            pack("first", first, &[("R-1", "warning")]),
            pack("second", second, &[("R-1", "error")]),
        ];
        let refusal = lint(packs).expect_err("a collision with a compliance pack");
        assert!(refusal.to_string().contains("demo@1.0.0:R-1"), "{refusal}");
    }
}
