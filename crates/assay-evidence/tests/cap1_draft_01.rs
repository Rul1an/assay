//! CAP-1 draft -01 next to -00: the same profile string, two sets of rules.
//!
//! The vectors are upstream's own (`normative/` for the fifteen both drafts share,
//! `normative-01/` for the twenty -01 adds). The expected first failure is stated here from
//! Assay's schema-first order; upstream lists every rule that fires.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use assay_evidence::{
    verify_cap1_conformance, verify_cap1_document, Cap1AdmissionLimits, Cap1Conformance, Cap1Draft,
    Cap1Refusal, Cap1Stage, Cap1SyntaxFault,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cap1")
        .join(name)
}

fn vector(id: &str) -> Vec<u8> {
    let name = format!("{id}.json");
    let shared = dir("normative").join(&name);
    let path = if shared.is_file() {
        shared
    } else {
        dir("normative-01").join(&name)
    };
    fs::read(path).expect("vector readable")
}

fn check(bytes: &[u8], draft: Cap1Draft) -> Result<Cap1Conformance, Cap1Refusal> {
    verify_cap1_conformance(bytes, &Cap1AdmissionLimits::default(), draft)
}

/// `accept`, the refusing rule, or the refusing stage when no rule was reached.
fn outcome(bytes: &[u8], draft: Cap1Draft) -> &'static str {
    match check(bytes, draft) {
        Ok(_) => "accept",
        Err(Cap1Refusal::Syntax(Cap1SyntaxFault::DuplicateKey)) => "duplicate-key",
        Err(refusal) => match (refusal.rule(), refusal.stage()) {
            (Some(rule), _) => rule.as_str(),
            (None, Cap1Stage::Schema) => "schema",
            (None, other) => panic!("unexpected {other:?} refusal"),
        },
    }
}

const R0: &str = "R0-shape";
const R1: &str = "R1-no-silent-remainder";
const R3: &str = "R3-withholding-digest-bound";
const R4: &str = "R4-denominator-basis";
const R6: &str = "R6-absence-is-scoped";
const R7: &str = "R7-incomplete-not-clean";
const R8: &str = "R8-supports-bounds-citation";

/// Every upstream -01 vector: id, first failure under -00, first failure under -01.
const VECTORS: [(&str, &str, &str); 35] = [
    ("PV-01", "accept", "accept"),
    ("PV-02", "accept", "accept"),
    ("PV-03", "accept", "accept"),
    ("PV-04", "accept", "accept"),
    ("PV-05", "accept", "accept"),
    ("PV-06", "schema", "accept"),
    ("NC-01", R1, R1),
    ("NC-02", "schema", "schema"),
    ("NC-03", R3, R3),
    ("NC-04", R4, R4),
    ("NC-05", R1, R1),
    ("NC-06", R6, R6),
    ("NC-07", R7, R7),
    ("NC-08", R8, R8),
    ("NC-09", R1, R1),
    ("NC-10", R7, R7),
    ("NC-11", "schema", "schema"),
    ("NC-12", "schema", "schema"),
    ("NC-13", "schema", "schema"),
    ("NC-14", "schema", "schema"),
    ("NC-15", "accept", R1),
    ("NC-16", "duplicate-key", "duplicate-key"),
    ("NC-17", "schema", "schema"),
    ("NC-18", "schema", "schema"),
    ("NC-19", "schema", "schema"),
    ("NC-20", "schema", "schema"),
    ("NC-21", "schema", "schema"),
    ("NC-22", "schema", "schema"),
    ("NC-23", R0, R0),
    ("NC-24", "schema", "schema"),
    ("NC-25", "schema", "schema"),
    ("NC-26", "accept", R7),
    ("NC-27", "accept", R8),
    ("NC-28", "accept", R8),
    ("NC-29", "accept", "schema"),
];

#[test]
fn every_upstream_vector_has_its_stated_outcome_under_both_drafts() {
    let mut wrong = Vec::new();
    for (id, draft_00, draft_01) in VECTORS {
        let bytes = vector(id);
        let got = (
            outcome(&bytes, Cap1Draft::Draft00),
            outcome(&bytes, Cap1Draft::Draft01),
        );
        if got != (draft_00, draft_01) {
            wrong.push(format!(
                "{id}: got {got:?}, want {:?}",
                (draft_00, draft_01)
            ));
        }
        // Upstream names a vector by its -01 verdict.
        assert_eq!(id.starts_with("PV"), draft_01 == "accept", "{id}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_table_names_every_vendored_vector_and_the_bytes_are_pinned() {
    let listed: BTreeSet<String> = VECTORS.iter().map(|(id, ..)| (*id).to_string()).collect();
    let mut on_disk = BTreeSet::new();
    for directory in ["normative", "normative-01"] {
        let sums = fs::read_to_string(dir(directory).join("SHA256SUMS")).expect("SHA256SUMS");
        for line in sums.lines() {
            let (digest, name) = line.split_once("  ").expect("two-space shasum format");
            let bytes = fs::read(dir(directory).join(name)).expect("listed vector exists");
            assert_eq!(hex::encode(Sha256::digest(&bytes)), digest, "{name}");
            assert!(
                on_disk.insert(name.trim_end_matches(".json").to_string()),
                "{name}"
            );
        }
    }
    assert_eq!(on_disk, listed);
    let files = fs::read_dir(dir("normative-01"))
        .expect("directory readable")
        .filter(|e| {
            let path = e.as_ref().expect("entry").path();
            path.extension().is_some_and(|x| x == "json")
        })
        .count();
    assert_eq!(files, 20, "a vector on disk is missing from SHA256SUMS");
}

#[test]
fn each_draft_names_its_own_pinned_schema() {
    // Literals, as the two NOTICE files state them: the constants cannot vouch for themselves.
    for (draft, sha256) in [
        (
            Cap1Draft::Draft00,
            "4453f216089543780bfecc4295cc4a61462fdc585b88d1e35b7d1aba79716b4a",
        ),
        (
            Cap1Draft::Draft01,
            "dee8c8b2d302cd1e535affde64f3b276f840d7d8211e3349c417457d25c71aa2",
        ),
    ] {
        let digest = hex::encode(Sha256::digest(draft.schema_json().as_bytes()));
        assert_eq!(digest, sha256);
        assert_eq!(draft.schema_sha256(), sha256);
        assert!(!draft.schema_json().contains("$ref"));
    }
    assert_ne!(
        Cap1Draft::Draft00.schema_source(),
        Cap1Draft::Draft01.schema_source()
    );
    assert_eq!(
        Cap1Draft::Draft01.name(),
        "draft-hillier-coverage-attestation-01"
    );
}

#[test]
fn the_document_entry_point_still_checks_draft_00() {
    for (id, draft_00, _) in VECTORS {
        let accepted = verify_cap1_document(&vector(id), &Cap1AdmissionLimits::default()).is_ok();
        assert_eq!(accepted, draft_00 == "accept", "{id}");
    }
}

#[test]
fn conformance_carries_the_draft_and_the_document_summary() {
    let conformance = check(&vector("PV-05"), Cap1Draft::Draft01).expect("PV-05 conforms");
    assert_eq!(conformance.draft, Cap1Draft::Draft01);
    assert_eq!(conformance.profile, "cap/1");
    assert_eq!(conformance.strata, 2);
    assert!(conformance.integrity_complete);
    assert_eq!(conformance.absence_assertions, 2);
}

fn edited(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut doc: Value =
        serde_json::from_slice(include_bytes!("fixtures/cap1/normative/PV-01.json"))
            .expect("PV-01 parses");
    edit(&mut doc);
    serde_json::to_vec(&doc).expect("serializes")
}

#[test]
fn r1_compares_unit_names_exactly_and_per_stratum() {
    // U+00E9 against U+0065 U+0301: no normalization, so these are two units.
    let two_spellings = edited(|d| {
        d["strata"][0]["unexamined"][0]["unit"] = json!("\u{e9}");
        d["strata"][0]["unexamined"][1]["unit"] = json!("e\u{301}");
    });
    assert_eq!(outcome(&two_spellings, Cap1Draft::Draft01), "accept");

    // The same name in two strata is two units: strata are never pooled.
    let two_strata = edited(|d| {
        let mut second = d["strata"][0].clone();
        second["id"] = json!("second");
        d["strata"].as_array_mut().expect("strata").push(second);
    });
    assert_eq!(outcome(&two_strata, Cap1Draft::Draft01), "accept");

    // An escaped spelling is the same name once decoded.
    let text = String::from_utf8(edited(|d| {
        d["strata"][0]["unexamined"][0]["unit"] = json!("unit-a");
        d["strata"][0]["unexamined"][1]["unit"] = json!("unit-b");
    }))
    .expect("UTF-8")
    .replace("unit-b", "\\u0075nit-a");
    let refusal = check(text.as_bytes(), Cap1Draft::Draft01).expect_err("same unit twice");
    assert_eq!(refusal.rule().map(|r| r.as_str()), Some(R1));
    assert!(refusal.to_string().ends_with("/strata/0/unexamined/1"));
    assert!(!refusal.to_string().contains("unit-a"), "{refusal}");
}

#[test]
fn r7_ties_unsupported_input_to_the_declared_completeness() {
    let doc = |complete: bool| {
        edited(|d| {
            d["strata"][0]["unexamined"][0]["disposition"] = json!("unsupported_input");
            d["integrity"]["complete"] = json!(complete);
            d["integrity"]["capped_to"] = json!("indeterminate");
        })
    };
    assert_eq!(outcome(&doc(true), Cap1Draft::Draft01), R7);
    assert_eq!(outcome(&doc(false), Cap1Draft::Draft01), "accept");
}

#[test]
fn a_count_written_with_a_zero_fraction_is_an_integer_in_draft_01() {
    // JSON Schema 2020-12 and both upstream verifiers read 6.0 and 60e-1 as the integer 6.
    for (eligible, examined) in [("6.0", "4"), ("6", "4.0"), ("60e-1", "0.4e1")] {
        let doc = format!(
            r#"{{"profile":"cap/1","subject":{{"kind":"k","ref":"r"}},"strata":[{{"id":"a",
            "population":"p","basis":{{"kind":"declared"}},"eligible":{eligible},
            "examined":{examined},"unexamined":[
            {{"unit":"x","disposition":"not_applicable"}},
            {{"unit":"y","disposition":"not_applicable"}}]}}],
            "integrity":{{"complete":true,"statement":"s"}}}}"#
        );
        assert_eq!(
            outcome(doc.as_bytes(), Cap1Draft::Draft01),
            "accept",
            "{doc}"
        );
        // -00 keeps its exact-integer count domain.
        assert_eq!(
            outcome(doc.as_bytes(), Cap1Draft::Draft00),
            "schema",
            "{doc}"
        );

        // The value is still counted, and a real fraction is still refused.
        let short = doc.replace(r#""y""#, r#""x""#);
        assert_eq!(outcome(short.as_bytes(), Cap1Draft::Draft01), R1);
        let fraction = doc.replace(&format!(r#""examined":{examined}"#), r#""examined":4.5"#);
        assert_eq!(outcome(fraction.as_bytes(), Cap1Draft::Draft01), "schema");
    }
}

#[test]
fn r8_binds_only_cited_strata_and_needs_one_non_empty_class() {
    let uncited_and_empty = edited(|d| {
        d["strata"].as_array_mut().expect("strata").push(json!({
            "id": "idle", "population": "p", "basis": {"kind": "declared"},
            "eligible": 0, "examined": 0, "unexamined": []
        }));
    });
    assert_eq!(outcome(&uncited_and_empty, Cap1Draft::Draft01), "accept");

    let one_empty_one_real = edited(|d| {
        d["strata"][0]["supports"] = json!(["", "absence-of-detector-finding"]);
    });
    assert_eq!(outcome(&one_empty_one_real, Cap1Draft::Draft01), "accept");
}

#[test]
fn counts_are_accepted_up_to_the_exact_integer_bound() {
    let at_bound = edited(|d| {
        d["strata"][0]["eligible"] = json!(9_007_199_254_740_991_u64);
        d["strata"][0]["examined"] = json!(9_007_199_254_740_989_u64);
    });
    assert_eq!(outcome(&at_bound, Cap1Draft::Draft01), "accept");

    // The float spelling is held to the same bounds before it is converted.
    let text = String::from_utf8(at_bound).expect("UTF-8");
    let bound = r#""eligible":9007199254740991"#;
    assert!(text.contains(bound));
    for (count, accepted) in [
        ("9007199254740991.0", true),
        ("9007199254740992.0", false),
        ("1e400", false),
        ("-1.0", false),
    ] {
        let doc = text.replace(bound, &format!(r#""eligible":{count}"#));
        let got = check(doc.as_bytes(), Cap1Draft::Draft01);
        assert_eq!(got.is_ok(), accepted, "{count}: {got:?}");
    }

    let zero = |count: &str| {
        format!(
            r#"{{"profile":"cap/1","subject":{{"kind":"k","ref":"r"}},"strata":[{{"id":"a",
            "population":"p","basis":{{"kind":"declared"}},"eligible":0,"examined":{count},
            "unexamined":[]}}],"integrity":{{"complete":true,"statement":"s"}}}}"#
        )
    };
    assert_eq!(
        outcome(zero("-0.0").as_bytes(), Cap1Draft::Draft01),
        "accept"
    );
}

#[test]
fn draft_01_refuses_fractions_that_round_to_integers() {
    let source = include_str!("fixtures/cap1/normative/PV-01.json");
    for (eligible, examined) in [
        ("6.0000000000000001", "4"),
        ("6", "3.99999999999999999"),
        ("9007199254740991.1", "9007199254740989"),
    ] {
        let doc = source
            .replace("\"eligible\": 6", &format!("\"eligible\": {eligible}"))
            .replace("\"examined\": 4", &format!("\"examined\": {examined}"));
        assert_eq!(
            outcome(doc.as_bytes(), Cap1Draft::Draft01),
            "schema",
            "{eligible}/{examined}"
        );
    }
}
