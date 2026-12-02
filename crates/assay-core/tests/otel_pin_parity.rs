//! Emit and ingest share one GenAI semconv pin: a commit, not a floating label.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use assay_core::config::otel::{OtelConfig, PromptCaptureMode, SemConvStability};
use assay_core::model::{TestResultRow, TestStatus};
use assay_core::otel::genai::GenAiSpanBuilder;
use assay_core::otel::pin::{
    require_known_semconv_version, ATTR_PROVIDER_NAME, ATTR_REQUEST_MODEL, ATTR_SYSTEM,
    GENAI_SEMCONV_PIN, PROVIDER_ASSAY,
};
use assay_core::otel::projection::project;
use assay_core::otel::semconv::{GenAiSemConv, V1_28_0};
use assay_core::otel::{export_jsonl, export_tool_spans_jsonl, OTelConfig, ToolObservation};
use assay_core::providers::llm::fake::FakeClient;
use assay_core::providers::llm::tracing::TracingLlmClient;
use assay_core::providers::llm::LlmClient;
use serde_json::{json, Value};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

const SEMCONV_REPO: &str = "open-telemetry/semantic-conventions-genai";
/// Tag commit of semantic-conventions-genai `v0.1.0` (2026-11-21), the repository's first release.
const RELEASE_COMMIT: &str = "d0e74ba6c48bcc4ded473b1828a8212f06b23753";
/// The pre-release commit Assay 8.0 pinned. Configurations written against 8.0 name it.
const PRERELEASE_COMMIT: &str = "434c91dcc34ed038e3048c07720ddfed2c6bddfc";

/// The four names `v0.1.0` dropped from the pre-release attribute table, each with what the
/// release puts in its place (`None`: dropped with no one-to-one successor). Numbers are upstream
/// pull requests in semantic-conventions-genai.
const RELEASE_DROPPED: &[(&str, Option<&str>)] = &[
    // Upstream PR 696: replaced by the structured `gen_ai.prompt.variables` object. Its CHANGELOG
    // entry names only the addition; the registry drops the singular name.
    ("gen_ai.prompt.variable", Some("gen_ai.prompt.variables")),
    // Upstream PR 374: dropped with the `gen_ai.client.token.usage` histogram it broke down.
    ("gen_ai.token.type", None),
    // Upstream PR 440: renamed.
    (
        "gen_ai.usage.cache_creation.input_tokens",
        Some("gen_ai.usage.cache_write.input_tokens"),
    ),
    // Upstream PR 571: workflows are recorded as agents.
    ("gen_ai.workflow.name", Some("gen_ai.agent.name")),
];

fn key_table(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .expect("extracted_genai_keys")
        .iter()
        .map(|v| v.as_str().expect("key").to_string())
        .collect()
}

fn semconv_source(lock: &Value) -> &Value {
    lock["upstream_sources"]
        .as_array()
        .expect("upstream_sources")
        .iter()
        .find(|s| s["type"] == "semconv")
        .expect("semconv source")
}

/// The one place this file parses a committed fixture.
fn fixture_json(dir: &str, file: &str) -> Value {
    let path = fixture_dir(dir).join(file);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn ingest_lock() -> Value {
    fixture_json("otel-mcp-ingest-v0", "upstream.lock.json")
}

fn emit_lock() -> Value {
    fixture_json("otel_projection", "upstream.lock.json")
}

fn sample_row() -> TestResultRow {
    TestResultRow {
        test_id: "pin-parity".into(),
        status: TestStatus::Pass,
        score: Some(1.0),
        cached: false,
        message: "ok".into(),
        details: json!({}),
        duration_ms: Some(1),
        fingerprint: None,
        skip_reason: None,
        attempts: None,
        error_policy_applied: None,
    }
}

fn collect_genai_keys(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k.starts_with("gen_ai.") {
                    into.insert(k.clone());
                }
                collect_genai_keys(v, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_genai_keys(item, into);
            }
        }
        _ => {}
    }
}

fn emitted_jsonl_genai_keys() -> BTreeSet<String> {
    let dir = tempfile::tempdir().expect("tempdir");
    let jsonl = dir.path().join("otel.jsonl");
    let cfg = OTelConfig {
        jsonl_path: Some(jsonl.clone()),
        redact_prompts: false,
    };
    export_jsonl(&cfg, "suite", &[sample_row()]).expect("export_jsonl");
    export_tool_spans_jsonl(
        &cfg,
        "run",
        &[ToolObservation {
            tool_name: "search".into(),
            claim_class_outcome: "supported".into(),
            subject: None,
        }],
    )
    .expect("export_tool_spans");

    let mut keys = BTreeSet::new();
    for line in std::fs::read_to_string(&jsonl)
        .expect("jsonl")
        .lines()
        .filter(|l| !l.is_empty())
    {
        let row: Value = serde_json::from_str(line).expect("jsonl row");
        collect_genai_keys(&row, &mut keys);
    }
    let projection = serde_json::to_value(project(
        &json!({
            "mcp_tools": ["search"],
            "policy_decisions": []
        }),
        None,
        None,
    ))
    .expect("projection value");
    collect_genai_keys(&projection, &mut keys);
    keys
}

#[test]
fn emit_and_ingest_share_one_semconv_pin() {
    let projection = project(&json!({}), None, None);
    let ingest = ingest_lock();
    let emit = emit_lock();
    let ingest_commit = semconv_source(&ingest)["commit"]
        .as_str()
        .expect("ingest commit");
    let emit_commit = semconv_source(&emit)["commit"]
        .as_str()
        .expect("emit commit");

    assert_eq!(
        emit_commit, ingest_commit,
        "emit and ingest lockfiles must name one commit"
    );
    assert_eq!(
        projection.semconv.otel_genai,
        format!("open-telemetry/semantic-conventions-genai@{ingest_commit}"),
        "projection.semconv.otel_genai must be the ingest pin, not a floating label"
    );
}

#[test]
fn emitted_genai_keys_exist_at_pinned_revision() {
    let lock = emit_lock();
    let commit = semconv_source(&lock)["commit"].as_str().expect("commit");
    assert_eq!(
        commit.len(),
        40,
        "pin must be a commit, not a version label such as 1.37.0-development"
    );
    assert!(
        commit.chars().all(|c| c.is_ascii_hexdigit()),
        "pin commit must be hex"
    );
    assert_ne!(commit, "1.37.0-development");

    for file in semconv_source(&lock)["files"].as_array().expect("files") {
        let sha = file["sha256"].as_str().expect("sha256");
        assert_eq!(sha.len(), 64, "vendored file hash must be sha256 hex");
    }

    let registered: BTreeSet<String> = lock["extracted_genai_keys"]
        .as_array()
        .expect("extracted_genai_keys")
        .iter()
        .map(|v| v.as_str().expect("key").to_string())
        .collect();
    assert!(
        registered.contains("gen_ai.provider.name"),
        "pinned table must include gen_ai.provider.name"
    );
    assert!(
        !registered.contains("gen_ai.system"),
        "retired gen_ai.system must not be in the pinned table"
    );
    assert!(
        !registered.contains("gen_ai.response.completion_tokens"),
        "unregistered token key must not be in the pinned table"
    );

    for key in emitted_jsonl_genai_keys() {
        assert!(
            registered.contains(&key),
            "{key} is not in the vendored registry at the pinned commit"
        );
    }
}

/// Public 6.3.1 names stay reachable. The facade forwards to
/// [`assay_core::otel::pin`]; it must not become a second version table.
#[test]
fn public_otel_names_forward_to_the_single_pin() {
    let table = V1_28_0::new(SemConvStability::StableOnly);
    assert_eq!(
        table.version(),
        GENAI_SEMCONV_PIN,
        "V1_28_0 must report the pin, not a second version string"
    );
    assert_eq!(table.system(), ATTR_SYSTEM);
    assert_eq!(table.request_model(), ATTR_REQUEST_MODEL);
    assert_eq!(table.system(), "gen_ai.system");
    assert_eq!(table.request_model(), "gen_ai.request.model");

    let unknown = OtelConfig {
        genai_semconv_version: "9.9.9".to_string(),
        ..Default::default()
    };
    let builder = GenAiSpanBuilder::new(&unknown);
    assert_eq!(
        builder.request_model(),
        ATTR_REQUEST_MODEL,
        "compat builder keys must come from pin.rs"
    );
    assert_eq!(builder.gen_ai_system(), (ATTR_SYSTEM, PROVIDER_ASSAY));
    require_known_semconv_version("9.9.9")
        .expect_err("production pin path must fail closed on unknown versions");
    unknown
        .validate()
        .expect_err("OtelConfig::validate must keep using the pin, not the compat fallback");
}

/// Emit writes the pin's provider attribute. The compatibility trait still
/// exposes retired `gen_ai.system`; that must not leak into emit/ingest.
#[test]
fn emit_uses_pin_not_deprecated_trait() {
    let table = V1_28_0::new(SemConvStability::StableOnly);
    assert_eq!(table.system(), ATTR_SYSTEM);
    assert_ne!(
        table.system(),
        ATTR_PROVIDER_NAME,
        "retired system key and current provider key must stay distinct"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let jsonl = dir.path().join("otel.jsonl");
    let cfg = OTelConfig {
        jsonl_path: Some(jsonl.clone()),
        redact_prompts: false,
    };
    export_jsonl(&cfg, "suite", &[sample_row()]).expect("export_jsonl");
    export_tool_spans_jsonl(
        &cfg,
        "run",
        &[ToolObservation {
            tool_name: "search".into(),
            claim_class_outcome: "supported".into(),
            subject: None,
        }],
    )
    .expect("export_tool_spans");

    let body = std::fs::read_to_string(&jsonl).expect("jsonl");
    for line in body.lines().filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_str(line).expect("jsonl row");
        let attrs = row["attributes"].as_object().expect("attributes");
        assert_eq!(
            attrs.get(ATTR_PROVIDER_NAME).and_then(|v| v.as_str()),
            Some(PROVIDER_ASSAY)
        );
        assert!(
            !attrs.contains_key(ATTR_SYSTEM),
            "emit must call the pin, not GenAiSemConv::system"
        );
        assert!(
            !attrs.contains_key(table.system()),
            "emit must not write the compatibility trait's system key"
        );
    }
}

/// The pin is the `v0.1.0` release's tag commit, not the pre-release commit it replaced.
#[test]
fn pin_names_the_v0_1_0_release_tag_commit() {
    assert_eq!(
        GENAI_SEMCONV_PIN,
        format!("{SEMCONV_REPO}@{RELEASE_COMMIT}"),
        "the pin must name the v0.1.0 tag commit"
    );
    let projection = project(&json!({}), None, None);
    assert_eq!(projection.semconv.otel_genai, GENAI_SEMCONV_PIN);
    assert_eq!(
        semconv_source(&emit_lock())["commit"],
        json!(RELEASE_COMMIT),
        "the emit lockfile must be derived from the release"
    );
    assert_eq!(
        semconv_source(&ingest_lock())["commit"],
        json!(RELEASE_COMMIT),
        "the ingest lockfile must be derived from the release"
    );
}

#[test]
fn release_pin_validates_as_repo_at_commit_and_as_bare_commit() {
    for version in [
        format!("{SEMCONV_REPO}@{RELEASE_COMMIT}"),
        RELEASE_COMMIT.to_string(),
    ] {
        require_known_semconv_version(&version)
            .unwrap_or_else(|e| panic!("release pin {version:?} must validate: {e}"));
        OtelConfig {
            genai_semconv_version: version.clone(),
            ..Default::default()
        }
        .validate()
        .unwrap_or_else(|e| panic!("a config naming {version:?} must validate: {e}"));
    }
    OtelConfig::default()
        .validate()
        .expect("the default config names the release pin");
}

/// 8.1 is a minor release: a configuration that names the 8.0 pin keeps validating, in both
/// forms the 8.0 check accepted.
#[test]
fn prerelease_pin_written_for_8_0_still_validates() {
    for version in [
        format!("{SEMCONV_REPO}@{PRERELEASE_COMMIT}"),
        PRERELEASE_COMMIT.to_string(),
    ] {
        require_known_semconv_version(&version)
            .unwrap_or_else(|e| panic!("8.0 pin {version:?} must still validate: {e}"));
        OtelConfig {
            genai_semconv_version: version.clone(),
            ..Default::default()
        }
        .validate()
        .unwrap_or_else(|e| panic!("an 8.0 config naming {version:?} must still validate: {e}"));
    }
}

/// Accepting a second revision must not widen the check into prefixes, labels or other
/// spellings of either commit.
#[test]
fn near_misses_of_either_pin_stay_unknown() {
    let near_misses = [
        "v0.1.0".to_string(),
        "0.1.0".to_string(),
        RELEASE_COMMIT[..8].to_string(),
        PRERELEASE_COMMIT[..8].to_string(),
        RELEASE_COMMIT.to_uppercase(),
        format!("{RELEASE_COMMIT} "),
        format!("{SEMCONV_REPO}@v0.1.0"),
        format!("{SEMCONV_REPO}@{}", &PRERELEASE_COMMIT[..8]),
        format!("open-telemetry/semantic-conventions@{RELEASE_COMMIT}"),
        format!("open-telemetry/semantic-conventions@{PRERELEASE_COMMIT}"),
        format!("{SEMCONV_REPO}@{RELEASE_COMMIT}@{PRERELEASE_COMMIT}"),
        String::new(),
        // Other spellings of an accepted revision: case, URL and `.git` forms, whitespace.
        format!("Open-Telemetry/Semantic-Conventions-GenAI@{RELEASE_COMMIT}"),
        format!("https://github.com/{SEMCONV_REPO}/commit/{RELEASE_COMMIT}"),
        format!("https://github.com/{SEMCONV_REPO}@{PRERELEASE_COMMIT}"),
        format!("{SEMCONV_REPO}.git@{RELEASE_COMMIT}"),
        format!("\n{SEMCONV_REPO}@{RELEASE_COMMIT}"),
        format!("{SEMCONV_REPO}@{PRERELEASE_COMMIT}\n"),
        format!("{SEMCONV_REPO}@{RELEASE_COMMIT} "),
        format!("{PRERELEASE_COMMIT}\t"),
    ];
    for version in near_misses {
        require_known_semconv_version(&version).expect_err(&format!(
            "{version:?} must stay an unknown genai_semconv_version"
        ));
    }
}

/// The pinned table is re-derived from the release registry: the four names the release
/// dropped are gone, and what replaced them is there.
#[test]
fn pinned_table_is_the_release_table() {
    let lock = emit_lock();
    let table = key_table(&lock["extracted_genai_keys"]);
    for (dropped, successor) in RELEASE_DROPPED {
        assert!(
            !table.contains(*dropped),
            "{dropped} was dropped by v0.1.0 and must not be in the pinned table"
        );
        if let Some(successor) = successor {
            assert!(
                table.contains(*successor),
                "{successor} replaced {dropped} in v0.1.0 and must be in the pinned table"
            );
        }
    }
    assert_eq!(
        table.len(),
        85,
        "v0.1.0 model/gen-ai/registry.yaml defines 85 gen_ai.* attributes"
    );
    let files: BTreeSet<&str> = semconv_source(&lock)["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|f| f["source_path"].as_str().expect("source_path"))
        .collect();
    assert!(
        files.contains("docs/gen-ai/execute-tool.md"),
        "v0.1.0 defines the execute_tool span Assay projects in execute-tool.md"
    );
}

/// Records every `gen_ai.*` field a span declares, whether or not a value is ever recorded.
struct DeclaredGenAiFields(Arc<Mutex<BTreeSet<String>>>);

impl<S: tracing::Subscriber> Layer<S> for DeclaredGenAiFields {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: Context<'_, S>,
    ) {
        let mut names = self.0.lock().expect("field-name lock");
        for field in attrs.metadata().fields() {
            if field.name().starts_with("gen_ai.") {
                names.insert(field.name().to_string());
            }
        }
    }
}

/// Every `gen_ai.*` attribute the tracing client's request span declares, in every capture mode.
fn tracing_client_genai_keys() -> BTreeSet<String> {
    let names = Arc::new(Mutex::new(BTreeSet::new()));
    let subscriber = tracing_subscriber::registry().with(DeclaredGenAiFields(names.clone()));
    let _guard = tracing::subscriber::set_default(subscriber);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    for capture_mode in [
        PromptCaptureMode::Off,
        PromptCaptureMode::BlobRef,
        PromptCaptureMode::RedactedInline,
    ] {
        let cfg = OtelConfig {
            capture_mode,
            capture_acknowledged: true,
            capture_requires_sampled_span: false,
            ..Default::default()
        };
        let client = TracingLlmClient::new(Arc::new(FakeClient::new("model".to_string())), cfg);
        runtime
            .block_on(client.complete("prompt", None))
            .expect("fake completion");
    }
    let keys = names.lock().expect("field-name lock").clone();
    keys
}

/// What accepting the 8.0 pin means: the attribute table does not change with it. Every `gen_ai.*`
/// name Assay emits has the same standing in both revisions' tables: in both, or in neither. The
/// pre-release table is kept in the emit lockfile so this is checked rather than asserted in prose.
///
/// Emit surfaces: `export_jsonl`, the tool spans, the capability-surface projection (called here,
/// and its golden with the enforcement span, pinned by `tests/otel_projection.rs`), the
/// tool-decision-truth projection (its golden, pinned byte-for-byte by
/// `tests/tdt_otel_projection.rs`), and every field the tracing client's request span declares in
/// each capture mode. "In neither" is that span's `gen_ai.prompt` (`redacted_inline` only): a
/// retired name absent from both tables, which the move leaves as it was. The same span echoes the
/// configured revision in `assay.semconv.genai`; `tests/otel_contract.rs` pins that.
#[test]
fn prerelease_alias_is_sound_for_every_emitted_name() {
    let lock = emit_lock();
    let release = key_table(&lock["extracted_genai_keys"]);
    let priors = lock["accepted_prior_revisions"]
        .as_array()
        .expect("accepted_prior_revisions");
    assert_eq!(priors.len(), 1, "exactly one accepted prior revision");
    let prior = &priors[0];
    assert_eq!(prior["commit"], json!(PRERELEASE_COMMIT));
    for version in [
        format!("{SEMCONV_REPO}@{PRERELEASE_COMMIT}"),
        PRERELEASE_COMMIT.to_string(),
    ] {
        require_known_semconv_version(&version)
            .expect("an accepted prior revision must validate in both forms");
    }
    let prior_table = key_table(&prior["extracted_genai_keys"]);
    for (dropped, _) in RELEASE_DROPPED {
        assert!(
            prior_table.contains(*dropped),
            "the prior table must be the pre-release table, which defines {dropped}"
        );
    }

    let mut emitted = emitted_jsonl_genai_keys();
    for golden in ["otel_projection", "tdt_otel_projection"] {
        collect_genai_keys(&fixture_json(golden, "expected.json"), &mut emitted);
    }
    let tracing_keys = tracing_client_genai_keys();
    for declared in [
        ATTR_PROVIDER_NAME,
        "gen_ai.usage.input_tokens",
        "gen_ai.prompt",
    ] {
        assert!(
            tracing_keys.contains(declared),
            "the tracing client's declared fields were not collected ({declared} missing)"
        );
    }
    emitted.extend(tracing_keys);

    for key in &emitted {
        assert_eq!(
            prior_table.contains(key),
            release.contains(key),
            "{key} has a different standing at the 8.0 pin than at the release pin, so naming \
             the 8.0 pin no longer selects nothing; decide what an 8.0 configuration means \
             before emitting it"
        );
    }
}
