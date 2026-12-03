use super::*;
use crate::types::{DsseSignature, TrustedKey};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::ed25519::signature::Signer;
use ed25519_dalek::{SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

const ARTIFACT_DIGEST: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const BUILDER: &str = "https://github.com/example/builder@refs/tags/v1";

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn spki_der(vk: &VerifyingKey) -> Vec<u8> {
    use ed25519_dalek::pkcs8::EncodePublicKey;
    vk.to_public_key_der().unwrap().as_bytes().to_vec()
}

/// Build a trust store with the given verifying key pinned; returns (store, key_id).
fn trust_with(vk: &VerifyingKey) -> (crate::trust::TrustStore, String) {
    let der = spki_der(vk);
    let key_id = format!("sha256:{}", sha256_hex(&der));
    let key = TrustedKey {
        key_id: key_id.clone(),
        algorithm: "Ed25519".to_string(),
        public_key: BASE64.encode(&der),
        description: None,
        added_at: None,
        expires_at: None,
        revoked: false,
    };
    (
        crate::trust::TrustStore::from_pinned_roots(vec![key]).unwrap(),
        key_id,
    )
}

/// A SLSA v1 `buildDefinition` with the two fields the spec requires.
fn build_definition() -> serde_json::Value {
    serde_json::json!({
        "buildType": "https://actions.github.io/buildtypes/workflow/v1",
        "externalParameters": {
            "workflow": {
                "ref": "refs/tags/v1.2.3",
                "repository": "https://github.com/example/pack",
                "path": ".github/workflows/release.yml"
            }
        }
    })
}

fn statement_json(subject_digest_hex: &str, predicate_type: &str, builder: &str) -> String {
    statement_with_build_definition(
        subject_digest_hex,
        predicate_type,
        builder,
        Some(build_definition()),
    )
}

fn statement_with_build_definition(
    subject_digest_hex: &str,
    predicate_type: &str,
    builder: &str,
    build_definition: Option<serde_json::Value>,
) -> String {
    let mut predicate = serde_json::json!({ "runDetails": { "builder": { "id": builder } } });
    if let Some(definition) = build_definition {
        predicate["buildDefinition"] = definition;
    }
    serde_json::json!({
        "_type": STATEMENT_TYPE_V1,
        "subject": [{ "name": "pack", "digest": { "sha256": subject_digest_hex } }],
        "predicateType": predicate_type,
        "predicate": predicate
    })
    .to_string()
}

/// A signed in-toto/SLSA DSSE envelope over `statement`, signed by `sk`.
fn signed_dsse(sk: &SigningKey, key_id: &str, statement: &str) -> crate::types::DsseEnvelope {
    let payload_bytes = statement.as_bytes().to_vec();
    let payload_b64 = BASE64.encode(&payload_bytes);
    let pae = provenance::build_pae(DSSE_PAYLOAD_TYPE, &payload_bytes);
    let sig = sk.sign(&pae);
    crate::types::DsseEnvelope {
        payload_type: DSSE_PAYLOAD_TYPE.to_string(),
        payload: payload_b64,
        signatures: vec![DsseSignature {
            key_id: key_id.to_string(),
            signature: BASE64.encode(sig.to_bytes()),
        }],
    }
}

fn subject() -> Subject {
    Subject {
        name: "mcp-pack".to_string(),
        version: "1.2.3".to_string(),
        digest: ARTIFACT_DIGEST.to_string(),
    }
}

fn clean_pinning() -> PinningInput {
    PinningInput {
        version_pinned: true,
        digest_pinned: Some(true),
        lockfile_digest: Some(ARTIFACT_DIGEST.to_string()),
        floating_source_ref: false,
        container_ref: Some(ContainerRef::DigestPinned),
    }
}

fn policy(level: u8) -> Policy {
    Policy {
        required_builder_id: Some(BUILDER.to_string()),
        required_slsa_build_level: SlsaLevel(level),
        require_rekor_inclusion: false,
        require_timestamp_freshness: false,
        require_consistency: false,
        require_witnessing: false,
    }
}

#[test]
fn valid_pinned_key_slsa_provenance_is_verified_and_clean() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: Some(ARTIFACT_DIGEST.to_string()),
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(2),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.dsse_signature,
        CheckStatus::Verified
    );
    assert_eq!(
        report.checks.provenance.slsa_provenance,
        CheckStatus::Verified
    );
    assert_eq!(
        report.checks.provenance.builder_identity,
        CheckStatus::Verified
    );
    assert_eq!(
        report.checks.integrity.subject_digest_binding,
        CheckStatus::Verified
    );
    assert_eq!(report.verified.slsa_build_level, SlsaLevel(2));
    assert_eq!(report.policy_result, PolicyResult::Pass);
    assert!(is_clean(&report));
}

/// DSSE protocol: "Either standard or URL-safe base64 encodings are allowed. Signers may use
/// either, and verifiers MUST accept either." The provenance envelope's payload and signature are
/// both URL-safe here, and it verifies exactly as the standard one does.
#[test]
fn url_safe_base64_provenance_envelope_is_verified() {
    use base64::engine::general_purpose::URL_SAFE;
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let mut statement: serde_json::Value = serde_json::from_str(&statement_json(
        hex_of(ARTIFACT_DIGEST),
        SLSA_PROVENANCE_PREDICATE,
        BUILDER,
    ))
    .unwrap();
    // "?" and ">" encode to "/" and "+" in standard base64, so the URL-safe payload differs.
    statement["predicate"]["note"] = serde_json::json!("???>>>");
    let mut env = signed_dsse(&sk, &key_id, &statement.to_string());
    let to_url_safe = |standard: &str| URL_SAFE.encode(BASE64.decode(standard).unwrap());
    let payload = to_url_safe(&env.payload);
    let signature = to_url_safe(&env.signatures[0].signature);
    assert_ne!(
        payload, env.payload,
        "payload has no + or / in standard form"
    );
    assert_ne!(
        signature, env.signatures[0].signature,
        "signature has no + or / in standard form"
    );
    env.payload = payload;
    env.signatures[0].signature = signature;
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: Some(ARTIFACT_DIGEST.to_string()),
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(2),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.dsse_signature,
        CheckStatus::Verified
    );
    assert_eq!(
        report.checks.integrity.subject_digest_binding,
        CheckStatus::Verified
    );
}

/// SLSA v1 provenance must say how the artifact was built: `buildDefinition.buildType` (a
/// non-empty string) and `buildDefinition.externalParameters` (an object) are required by the
/// spec. A signed statement without them is not provenance at any level, whatever else verifies.
#[test]
fn provenance_without_a_build_definition_reaches_no_slsa_level() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let mut no_type = build_definition();
    no_type.as_object_mut().unwrap().remove("buildType");
    let mut empty_type = build_definition();
    empty_type["buildType"] = serde_json::json!("");
    let mut number_type = build_definition();
    number_type["buildType"] = serde_json::json!(7);
    let mut no_params = build_definition();
    no_params
        .as_object_mut()
        .unwrap()
        .remove("externalParameters");
    let mut list_params = build_definition();
    list_params["externalParameters"] = serde_json::json!(["--release"]);
    let cases = [
        ("no buildDefinition", None),
        (
            "buildDefinition not an object",
            Some(serde_json::json!("github-actions")),
        ),
        ("no buildType", Some(no_type)),
        ("empty buildType", Some(empty_type)),
        ("non-string buildType", Some(number_type)),
        ("no externalParameters", Some(no_params)),
        ("externalParameters not an object", Some(list_params)),
    ];
    for (label, definition) in cases {
        let env = signed_dsse(
            &sk,
            &key_id,
            &statement_with_build_definition(
                hex_of(ARTIFACT_DIGEST),
                SLSA_PROVENANCE_PREDICATE,
                BUILDER,
                definition,
            ),
        );
        let report = verify_supply_chain(VerifyInput {
            subject: subject(),
            expected_artifact_digest: Some(ARTIFACT_DIGEST.to_string()),
            provenance: ProvenanceInput::Dsse(env),
            pinning: clean_pinning(),
            policy: policy(2),
            trust_store: &store,
        });
        // The signature itself is fine; what it signs is not SLSA provenance.
        assert_eq!(
            report.checks.provenance.dsse_signature,
            CheckStatus::Verified,
            "{label}"
        );
        assert_eq!(report.verified.slsa_build_level, SlsaLevel(0), "{label}");
        assert_eq!(
            report.checks.provenance.slsa_provenance,
            CheckStatus::Failed,
            "{label}"
        );
        assert_ne!(report.policy_result, PolicyResult::Pass, "{label}");
    }
}

/// The ceiling is reached through `verify_supply_chain`, not through `decode_bounded`.
///
/// #1969's defect was three flows that each decoded before checking anything. A helper that no
/// flow calls leaves all three exactly as they were, so each flow is driven with an oversized
/// payload through its own real entry point.
#[test]
fn an_oversized_provenance_payload_is_refused_before_it_is_decoded() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let mut env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    // Two megabytes of base64, over the one-megabyte ceiling. The signature is left intact so the
    // only thing that changed is the size.
    env.payload = "A".repeat(2 * 1024 * 1024);
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: Some(ARTIFACT_DIGEST.to_string()),
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(2),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.dsse_signature,
        CheckStatus::UnsupportedFormat,
        "an oversized payload must be refused as unsupported, not reported as a failed signature. \
         `Failed` would be true with the bound removed too -- 2 MiB of 'A' is valid base64 and its \
         signature does not verify -- so asserting it would prove nothing about the ceiling"
    );
    assert_ne!(report.policy_result, PolicyResult::Pass);
    assert!(!is_clean(&report));
}

#[test]
fn missing_provenance_is_not_present_never_clean() {
    let store = crate::trust::TrustStore::new();
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::None,
        pinning: clean_pinning(),
        policy: policy(2),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.slsa_provenance,
        CheckStatus::NotPresent
    );
    assert_eq!(report.policy_result, PolicyResult::Incomplete);
    assert!(!is_clean(&report));
}

#[test]
fn pep740_npm_are_unsupported_format_never_pass() {
    let store = crate::trust::TrustStore::new();
    for kind in [
        UnsupportedProvenance::Pep740,
        UnsupportedProvenance::NpmProvenance,
    ] {
        let report = verify_supply_chain(VerifyInput {
            subject: subject(),
            expected_artifact_digest: None,
            provenance: ProvenanceInput::Unsupported(kind),
            pinning: clean_pinning(),
            policy: policy(2),
            trust_store: &store,
        });
        assert_eq!(
            report.checks.provenance.slsa_provenance,
            CheckStatus::UnsupportedFormat
        );
        assert_eq!(
            report.checks.provenance.sigstore_bundle,
            CheckStatus::UnsupportedFormat
        );
        assert!(!is_clean(&report));
        assert_eq!(report.policy_result, PolicyResult::Incomplete);
    }
}

#[test]
fn subject_digest_mismatch_fails() {
    let sk = SigningKey::from_bytes(&[9u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let env = signed_dsse(
        &sk,
        &key_id,
        &statement_json("deadbeef", SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(1),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.integrity.subject_digest_binding,
        CheckStatus::SubjectDigestMismatch
    );
    assert_eq!(report.policy_result, PolicyResult::Fail);
}

#[test]
fn declared_l3_but_unverifiable_fails() {
    let sk = SigningKey::from_bytes(&[3u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(3),
        trust_store: &store,
    });
    assert_eq!(report.verified.slsa_build_level, SlsaLevel(2));
    assert_eq!(
        report.checks.provenance.slsa_provenance,
        CheckStatus::Failed
    );
    assert_eq!(report.policy_result, PolicyResult::Fail);
}

#[test]
fn builder_identity_mismatch() {
    let sk = SigningKey::from_bytes(&[5u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(
            hex_of(ARTIFACT_DIGEST),
            SLSA_PROVENANCE_PREDICATE,
            "https://evil/builder",
        ),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(1),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.builder_identity,
        CheckStatus::IdentityMismatch
    );
    assert_eq!(report.policy_result, PolicyResult::Fail);
}

/// `builder_identity` reports what was checked against the policy. A builder id the policy did not
/// ask for is not verified against anything, so it is `not_applicable`, never `verified`. One row
/// per arm of the comparison, so a change to any arm is seen.
#[test]
fn builder_identity_reports_only_what_the_policy_required() {
    let sk = SigningKey::from_bytes(&[6u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let without_builder_id = || {
        let mut statement: serde_json::Value = serde_json::from_str(&statement_json(
            hex_of(ARTIFACT_DIGEST),
            SLSA_PROVENANCE_PREDICATE,
            BUILDER,
        ))
        .unwrap();
        statement["predicate"]
            .as_object_mut()
            .unwrap()
            .remove("runDetails");
        statement.to_string()
    };
    let with_builder =
        |builder: &str| statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, builder);
    let cases = [
        (
            "required and matching",
            Some(BUILDER),
            with_builder(BUILDER),
            CheckStatus::Verified,
        ),
        (
            "required and different",
            Some(BUILDER),
            with_builder("https://evil/builder"),
            CheckStatus::IdentityMismatch,
        ),
        (
            "required and absent",
            Some(BUILDER),
            without_builder_id(),
            CheckStatus::IdentityMismatch,
        ),
        (
            "not required, present",
            None,
            with_builder(BUILDER),
            CheckStatus::NotApplicable,
        ),
        (
            "not required, absent",
            None,
            without_builder_id(),
            CheckStatus::NotApplicable,
        ),
    ];
    for (label, required, statement, want) in cases {
        let report = verify_supply_chain(VerifyInput {
            subject: subject(),
            expected_artifact_digest: None,
            provenance: ProvenanceInput::Dsse(signed_dsse(&sk, &key_id, &statement)),
            pinning: clean_pinning(),
            policy: Policy {
                required_builder_id: required.map(str::to_string),
                ..policy(1)
            },
            trust_store: &store,
        });
        assert_eq!(report.checks.provenance.builder_identity, want, "{label}");
    }

    // Reporting `not_applicable` instead of `verified` moves no level and no policy result: the
    // policy that asks for no builder still reaches L2 on signed, bound, build-describing provenance.
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: Some(ARTIFACT_DIGEST.to_string()),
        provenance: ProvenanceInput::Dsse(signed_dsse(&sk, &key_id, &with_builder(BUILDER))),
        pinning: clean_pinning(),
        policy: Policy {
            required_builder_id: None,
            ..policy(2)
        },
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.builder_identity,
        CheckStatus::NotApplicable
    );
    assert_eq!(
        report.checks.provenance.slsa_provenance,
        CheckStatus::Verified
    );
    assert_eq!(report.verified.slsa_build_level, SlsaLevel(2));
    assert_eq!(report.policy_result, PolicyResult::Pass);
    assert!(is_clean(&report));
}

#[test]
fn floating_source_ref_is_policy_not_satisfied() {
    let store = crate::trust::TrustStore::new();
    let mut pinning = clean_pinning();
    pinning.floating_source_ref = true;
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::None,
        pinning,
        policy: policy(0),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.pinning.no_floating_source_ref,
        CheckStatus::PolicyNotSatisfied
    );
    assert_eq!(report.policy_result, PolicyResult::Fail);
}

#[test]
fn lockfile_digest_mismatch_fails() {
    let store = crate::trust::TrustStore::new();
    let mut pinning = clean_pinning();
    pinning.lockfile_digest =
        Some("sha256:9999999999999999999999999999999999999999999999999999999999999999".to_string());
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::None,
        pinning,
        policy: policy(0),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.pinning.lockfile_subject_matches_artifact,
        CheckStatus::Failed
    );
    assert_eq!(report.policy_result, PolicyResult::Fail);
}

#[test]
fn trust_root_missing_is_trust_root_unavailable() {
    let sk = SigningKey::from_bytes(&[1u8; 32]);
    let store = crate::trust::TrustStore::new();
    let env = signed_dsse(
        &sk,
        "sha256:notinstore",
        &statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(1),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.dsse_signature,
        CheckStatus::TrustRootUnavailable
    );
    assert!(!is_clean(&report));
}

#[test]
fn unsupported_predicate_is_unsupported_format() {
    let sk = SigningKey::from_bytes(&[2u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(
            hex_of(ARTIFACT_DIGEST),
            "https://example/other-predicate/v1",
            BUILDER,
        ),
    );
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(1),
        trust_store: &store,
    });
    assert_eq!(
        report.checks.provenance.slsa_provenance,
        CheckStatus::UnsupportedFormat
    );
}

#[test]
fn invalid_signature_is_failed_not_trust_root() {
    let sk = SigningKey::from_bytes(&[8u8; 32]);
    let (store, key_id) = trust_with(&sk.verifying_key());
    let mut env = signed_dsse(
        &sk,
        &key_id,
        &statement_json(hex_of(ARTIFACT_DIGEST), SLSA_PROVENANCE_PREDICATE, BUILDER),
    );
    env.signatures[0].signature = BASE64.encode([0u8; 64]);
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::Dsse(env),
        pinning: clean_pinning(),
        policy: policy(1),
        trust_store: &store,
    });
    assert_eq!(report.checks.provenance.dsse_signature, CheckStatus::Failed);
}

#[test]
fn carrier_is_value_free_and_vsa_mappable() {
    let store = crate::trust::TrustStore::new();
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::None,
        pinning: clean_pinning(),
        policy: policy(0),
        trust_store: &store,
    });
    let v = serde_json::to_value(&report).unwrap();
    assert_eq!(v["schema"], SCHEMA);
    assert!(v["subject"]["digest"].is_string());
    assert_eq!(v["declared"]["required_slsa_build_level"], "L0");
    assert_eq!(v["verified"]["slsa_build_level"], "L0");
    assert!(v["policy_result"].is_string());
    assert!(v["non_claims"].as_array().unwrap().len() >= 4);
}

#[test]
fn sigstore_bundle_parse_failure_is_failed_never_verified() {
    let store = crate::trust::TrustStore::new();
    let report = verify_supply_chain(VerifyInput {
        subject: subject(),
        expected_artifact_digest: None,
        provenance: ProvenanceInput::SigstoreBundle(Box::new(SigstoreBundleInput {
            bundle_json: b"not a bundle".to_vec(),
            fulcio_roots: vec![],
            fulcio_intermediates: vec![],
            rekor_trusted_root_json: b"{}".to_vec(),
            now_unix_secs: 1_750_000_000,
            expected_san: "x".to_string(),
            expected_issuer: "y".to_string(),
        })),
        pinning: clean_pinning(),
        policy: policy(0),
        trust_store: &store,
    });
    let p = &report.checks.provenance;
    assert_eq!(p.sigstore_bundle, CheckStatus::Failed);
    assert_eq!(p.cert_chain, CheckStatus::Failed);
    assert_eq!(p.identity, CheckStatus::Failed);
    assert_eq!(p.dsse_pae, CheckStatus::Failed);
    assert_eq!(p.rekor_inclusion, CheckStatus::Failed);
    assert_eq!(p.timestamp_freshness, CheckStatus::NotChecked);
    assert_eq!(p.consistency, CheckStatus::NotChecked);
    assert_eq!(p.witnessing, CheckStatus::NotChecked);
    assert_eq!(report.policy_result, PolicyResult::Fail);
    assert!(!is_clean(&report));
}
