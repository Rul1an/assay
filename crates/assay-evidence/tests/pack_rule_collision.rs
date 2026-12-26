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
use serde_json::{json, Value};
use std::io::Cursor;

/// `demo@1.0.0` with a rule per `(id, severity)`, which this bundle breaks. `from` ends up in the
/// description, so a reader can tell the definitions apart.
fn pack(from: &str, kind: &str, rules: &[(&str, &str)]) -> LoadedPack {
    named_pack("demo", from, kind, rules)
}

fn named_pack(name: &str, from: &str, kind: &str, rules: &[(&str, &str)]) -> LoadedPack {
    pack_that_checks(
        json!({ "type": "event_count", "min": 100 }),
        name,
        from,
        kind,
        rules,
    )
}

fn pack_that_checks(
    check: Value,
    name: &str,
    from: &str,
    kind: &str,
    rules: &[(&str, &str)],
) -> LoadedPack {
    let rules: Vec<_> = rules
        .iter()
        .map(|(id, severity)| {
            json!({
                "id": id,
                "severity": severity,
                "description": format!("{id} from {from}"),
                "check": check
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
        let first = || pack("first", first, &[("R-1", "warning")]);
        let second = || pack("second", second, &[("R-1", "error")]);
        for packs in [
            vec![first(), second()],
            vec![first(), first(), second()],
            vec![first(), second(), first()],
        ] {
            let refusal = lint(packs).expect_err("a collision with a compliance pack");
            assert!(refusal.to_string().contains("demo@1.0.0:R-1"), "{refusal}");
        }
    }
}

/// A pack that is named twice is one pack, also for the rule that a compliance pack refuses a second
/// definition: there is only one. The report names the pack and its disclaimer once.
#[test]
fn a_pack_that_is_named_twice_is_one_pack() {
    for kind in ["compliance", "security"] {
        let demo = || pack("demo", kind, &[("R-1", "error")]);
        let once = lint(vec![demo()]).expect("lint");
        let twice = lint(vec![demo(), demo()]).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let said = |result: &LintReportWithPacks| {
            let meta = result.pack_meta.clone().expect("pack metadata");
            let packs: Vec<_> = meta.packs.into_iter().map(|p| p.digest).collect();
            (packs, meta.disclaimer, result.report.findings.len())
        };
        assert_eq!(said(&twice), said(&once), "{kind}");
        assert_eq!(said(&once).0.len(), 1, "{kind}");
        assert_eq!(findings(vec![demo(), demo()]), findings(vec![demo()]));
    }
}

/// With another definition in between, the pack that is named last wins, and it is still one pack: its
/// rules stay together at the place where it was named first.
#[test]
fn a_pack_that_is_named_again_after_another_wins_at_its_first_place() {
    let strict = || pack("strict", "security", &[("R-1", "error"), ("R-2", "error")]);
    let lenient = || {
        pack(
            "lenient",
            "security",
            &[("R-1", "warning"), ("R-3", "warning")],
        )
    };
    // Control: the pack in between replaces the rule when it is the last one.
    assert_eq!(
        findings(vec![strict(), lenient()]),
        [
            found("R-2", Severity::Error, "strict"),
            found("R-1", Severity::Warn, "lenient"),
            found("R-3", Severity::Warn, "lenient"),
        ]
    );
    assert_eq!(
        findings(vec![strict(), lenient(), strict()]),
        [
            found("R-1", Severity::Error, "strict"),
            found("R-2", Severity::Error, "strict"),
            found("R-3", Severity::Warn, "lenient"),
        ]
    );
}

/// `R-1` of `demo@1.0.0`, with this check, from a file of its own.
fn demo_that_checks(check: &Value, kind: &str) -> LoadedPack {
    pack_that_checks(check.clone(), "demo", "demo", kind, &[("R-1", "warning")])
}

fn equals(value: Value) -> Value {
    json!({ "type": "json_path_exists", "paths": ["/data/n"], "value_equals": value })
}

/// Two files can have one digest and still hold two definitions: the digest writes some different
/// numbers in one way, and it leaves out the type and the payload of a check that this version does not
/// know. A compliance pack refuses such a pair. The same file twice is one pack.
#[test]
fn an_equal_digest_is_not_yet_the_same_pack() {
    let condition = |value: Value| {
        json!({
            "type": "conditional",
            "condition": { "all": [{ "path": "/data/n", "equals": value }] },
            "then": { "type": "json_path_exists", "paths": ["/data/m"] }
        })
    };
    let future = |name: &str| json!({ "type": name, "payload": name });
    for (one, two) in [
        (equals(json!(1)), equals(json!(1.0))),
        (condition(json!(1)), condition(json!(1.0))),
        // Two integers that are one number as a double.
        (
            equals(json!(9_007_199_254_740_992_u64)),
            equals(json!(9_007_199_254_740_993_u64)),
        ),
        (future("future_a"), future("future_b")),
    ] {
        let (first, second) = (
            demo_that_checks(&one, "compliance"),
            demo_that_checks(&two, "compliance"),
        );
        // Control: the digest does not tell them apart.
        assert_eq!(first.digest, second.digest, "{one}");
        assert!(lint(vec![first.clone(), first.clone()]).is_ok(), "{one}");
        for packs in [
            vec![first.clone(), second.clone()],
            vec![second.clone(), first.clone()],
            vec![first.clone(), first.clone(), second.clone()],
            vec![first.clone(), second.clone(), first.clone()],
        ] {
            let refusal = lint(packs).expect_err("two definitions in a compliance pack");
            assert!(refusal.to_string().contains("demo@1.0.0:R-1"), "{refusal}");
        }
    }
}

/// For the other kinds the last of such a pair runs, as for any two packs.
#[test]
fn the_last_definition_runs_also_when_the_digests_are_equal() {
    let one = demo_that_checks(&equals(json!(1)), "security");
    let float = demo_that_checks(&equals(json!(1.0)), "security");
    let ran = |packs| {
        let report = lint(packs).expect("lint").report;
        let findings = report.findings.into_iter();
        let mut messages = findings
            .filter(|finding| finding.rule_id == "demo@1.0.0:R-1")
            .map(|finding| finding.message);
        let message = messages.next().expect("a finding");
        assert_eq!(messages.next(), None, "the rule runs once");
        message
    };
    let (says_one, says_float) = (ran(vec![one.clone()]), ran(vec![float.clone()]));
    assert_ne!(says_one, says_float);
    assert_eq!(ran(vec![one.clone(), float.clone()]), says_float);
    assert_eq!(ran(vec![float.clone(), one.clone()]), says_one);
    assert_eq!(ran(vec![one.clone(), float, one]), says_one);

    // Neither file has a rule that can run, and the report says so once.
    let future = |name: &str| demo_that_checks(&json!({ "type": name }), "security");
    let report = lint(vec![future("future_a"), future("future_b")]).expect("lint");
    let skipped = &report.report.skipped_rules;
    let skipped: Vec<_> = skipped.iter().map(|rule| &rule.rule_id).collect();
    assert_eq!(skipped, ["demo@1.0.0:R-1"]);
}
