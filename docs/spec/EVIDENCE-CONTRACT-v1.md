# Evidence Contract v1 — Versioning and Freeze Policy

**Status:** Normative (freeze as of 2026-02)
**Scope:** Bundle container, evidence event envelope, and pack compatibility.
**Positioning (informational):** Assay Evidence = CloudEvents + W3C Trace Context + Deterministic Bundle.
**Related:** [ADR-006 Evidence Contract](../architecture/ADR-006-Evidence-Contract.md), [ADR-007 Deterministic Provenance](../architecture/ADR-007-Deterministic-Provenance.md).

**Governance:** Changes to this document MUST follow the versioning and deprecation policy set out in §5 (deprecation) and §2/§4 (version axes and breaking-change rules): no breaking changes without a new major Assay Evidence Spec version or bundle schema_version, with migration notes. Additive clarifications and version history entries are allowed within v1.

## 1. Terminology and layers

| Layer | Identifier | Meaning |
|-------|------------|---------|
| **Assay Evidence Spec** | v1.0 (string) | Assay’s envelope + payload contract per ADR-006. Implemented as `ASSAY_EVIDENCE_SPEC_VERSION = "1.0"` in code. |
| Bundle container | schema_version = 1 (integer) | Manifest and .tar.gz layout. Only value 1 is valid for v1; any other is rejected by verify/reader. |
| Pack compatibility | evidence_schema_version: "1.0" | Packs declare the Assay Evidence Spec version they support. **Interpretation (Pack Engine v1 policy):** Pack engines MUST interpret this field as follows. For v1 freeze: *exact match* on `"1.0"` (only bundles with Assay Evidence Spec v1.0 and bundle schema_version 1 are accepted). If the field is absent, assume v1.0; lint SHOULD warn when `evidence_schema_version` is absent, even if pack engines default it to v1.0 for backward compatibility. If the value is present and not recognized, the pack engine MUST fail closed (reject) unless explicitly configured otherwise. This is a contract between pack engine and pack. Enforcement lives in the pack engine and lint layer, not in evidence verify. Future Pack Engine specs MAY adopt SemVer range semantics; build metadata is ignored; prerelease has lower precedence than release. |

**Naming note:** *CloudEvents* `specversion` is the string `"1.0"` (CloudEvents context attribute). *Assay Evidence Spec* is Assay’s contract version (also `"1.0"` for v1). They are distinct concepts; tooling and tickets should distinguish “CloudEvents specversion” from “Assay Evidence Spec”. Code and tooling SHOULD use distinct constant names for these axes (`CE_SPECVERSION` for CloudEvents; `ASSAY_EVIDENCE_SPEC_VERSION` for Assay Evidence) and SHOULD avoid ambiguous names such as `SPEC_VERSION` in new code.

**Source of truth for breaking changes:** This spec and the bundle manifest schema_version. Event envelope or payload changes that break existing consumers require a new spec version (e.g. v2) or a new bundle schema_version, with migration notes.

## 2. Compatibility matrix

| Producer | Consumer | Bundle schema_version | Result |
|----------|----------|------------------------|--------|
| Assay Evidence Spec v1.0 | Assay Evidence Spec v1.0 | 1 | Supported. |
| Assay Evidence Spec v1.1 (additive) | Assay Evidence Spec v1.0 | 1 | Supported by verify. v1.x stays in schema_version 1. Pack engine policy may be stricter (see note below). |
| Assay Evidence Spec v1.0 | Pack evidence_schema_version "1.0" | 1 | Supported. |
| Any | verify/reader | != 1 | Rejected. schema_version is fixed at 1 for v1; any other value is rejected. |

**Note (pack vs verify):** Evidence verify accepts v1.x additive bundles (schema_version 1). Pack engines that enforce exact match on `"1.0"` may reject bundles produced with Assay Evidence Spec v1.1+ until the pack or engine is updated. So: supported by verify; pack engine policy may be stricter than verify.

**Normative rule:** For Evidence Contract v1, the only supported bundle container axis is schema_version 1, and the baseline Assay Evidence Spec is v1.0. Verify MAY accept v1.x additive bundles (see note above). Pack engine policy MAY require exact 1.0 (see §1); that match is enforced by the pack engine/lint, not by evidence verify.

**Version axes and evolution (mechanically testable):**
- In v1, bundle schema_version is always 1. There is no schema_version 2 while the Assay Evidence Spec is v1.x.
- Any bundle schema_version greater than 1 is outside Assay Evidence Spec v1.x and therefore requires Assay Evidence Spec v2+ with migration notes.
- Assay Evidence Spec minor (v1.1, v1.2, …) MAY contain only additive changes (new optional fields, new event types). Breaking changes are not allowed within v1.x.
- **Breaking change rule:** (1) Container/layout breaking ⇒ bundle schema_version bump (e.g. 2) with migration notes. (2) Meaning or payload breaking for an existing event type ⇒ new type identifier (preferred) or Assay Evidence Spec major (v2). Prefer adding a new type over bumping the spec major to reduce disruption for tooling.

## 3. CloudEvents invariants

**Canonical split (use consistently):** CE-required = specversion, type, source, id. Assay-required = time, assay* extensions, datacontenttype, data. No other attribute is CloudEvents-required beyond those four.

- **Required (CloudEvents v1.x minimum only):** specversion, type, source, id. (`time` is not required by CloudEvents v1.x.)
- **Required by Assay (stricter-than-CloudEvents):** time; assay-flattened fields (assayrunid, assayseq, assayproducer, assayproducerversion, assaycontenthash) per ADR-006; datacontenttype and data for the payload. Assay requires time even though CloudEvents does not; downstream tooling that validates CloudEvents “by the book” should treat this as an Assay-specific requirement.
- **Constant:** Assay Evidence Spec v1 uses CloudEvents 1.0 (specversion=`"1.0"`). Any change to envelope versioning requires a new Assay Evidence Spec major (v2).
- **Free/optional:** traceparent, tracestate, subject, and other CloudEvents extensions as defined in ADR-006 (optional where stated).
- **Type naming:** Event type is a stable namespaced identifier (recommended: reverse-DNS or dot-separated; e.g. assay.profile.started, assay.tool.decision). No whitespace; ASCII recommended; treat as case-sensitive. New event types (new identifier values) are additive and allowed. Changing the meaning or payload schema of an existing type is breaking and requires a new type identifier (preferred) or new spec version. (Use “URN” only when referring to URI-style identifiers such as urn:assay:….)

## 4. Schema evolution rules

- **Additive only for v1:** New optional fields and new event types are allowed. New fields MUST be optional or have defined default/absence semantics so existing consumers remain valid; producers MUST NOT introduce new required fields in an existing event type within v1.x.
- **Producers MUST NOT:** Emit duplicate keys in event JSON at any nesting level (avoids parser confusion / differential parsing); change the meaning of existing fields within v1; reuse an existing event type with an incompatible payload (use a new type identifier instead). JSON (RFC 8259) says object member names SHOULD be unique; Assay requires MUST NOT for safety.
- **No semantic change:** The meaning of existing fields MUST NOT change.
- **No type change:** Changing the type of an existing field is breaking.
- **Removal or rename:** Breaking. Allowed only after deprecation window and only in a new spec version (v2) or new bundle schema_version, with migration notes.
- **Unknown fields (compatibility mode vs strict JSON):** Verify/reader MUST accept events that contain unknown JSON object keys, *unless* one of the following applies (closed list): duplicate keys at any nesting level, event line bytes not valid UTF-8 or invalid Unicode escapes (including lone surrogates)—event lines are UTF-8 NDJSON (events.ndjson), manifest or event size limit exceeded, event count limit exceeded, decompression limit exceeded. No other condition may be used to reject solely on “unknown” keys. **Compatibility mode:** Unknown keys MUST be ignored by consumers. **Strict JSON (parser hardening):** The conditions above are the only security overrides; this aligns with JCS/canonical JSON and fail-closed verification. Limit values used by security overrides MUST have a documented source of truth if intended to be normative across implementations; in the reference implementation these defaults live in `VerifyLimits`. Otherwise, such checks are implementation hardening behavior and MUST be documented by the verifier.
- **Unknown manifest keys:** The same rule covers `manifest.json`: verify MUST accept keys schema_version 1 does not define. `manifest.json` is bound into neither `run_root` nor `bundle_id`, so such a key, an extra `files` entry, or an altered `producer` value is a producer's claim that verification does not check. The reference implementation names the keys it accepted without checking (`assay evidence verify` on stderr, `assay evidence show` in its table and as `manifest_unrecognised_keys` in JSON) and refuses none of them; strictness belongs to a future schema_version.

### 4.1 New event types (compatibility)

**Policy (normative):** A new evidence event type string MUST NOT be introduced unless:

1. It is added to the [Event types (v1)](#42-event-types-v1) registry table.
2. Its payload contract is documented in [ADR-006](../architecture/ADR-006-Evidence-Contract.md) or the relevant spec: at minimum the type string, payload shape (required/optional fields + types), semantics (1–2 sentences), and versioning posture (v1 additive-only; breaking ⇒ new type or v2). A field-level contract is required; full JSON Schema is not.
3. At least one conformance test verifies that an event of this type passes verify (happy path) and checks at least one required invariant. The payload must be validated/decoded by the consumer(s) that are supposed to understand it—at minimum: evidence verify can parse the envelope and content-hash invariants hold. **At minimum, the test MUST assert: (a) verify succeeds, and (b) assaycontenthash matches the canonicalized v1 content-hash input (directly or indirectly via verify).** Lint/explore coverage is optional. Stable event types MUST have at least one type-specific conformance test that checks a payload-level invariant beyond envelope/hash validity.

Existing type strings MUST NOT change payload meaning; breaking changes require a new type string.

This policy applies to any new type intended for production/stable use. Experimental and test-only types MUST still be registered, but MAY use TBD links and MAY use weaker test coverage; they MUST NOT be emitted by default in released builds. Experimental rows whose payload contract points to a plan are provisional: they MAY be emitted only by an explicitly invoked experimental/importer surface, and MUST NOT be emitted by default or implicit evidence-export paths until the payload contract and conformance tests are merged. **A type may only be marked experimental or test-only temporarily; promotion to stable requires the full bar (schema link + conformance test) and MUST be recorded in version history.**

Version suffixes in the type string (e.g. `.v1`) are allowed but not required; use them when the payload contract itself is versioned independently (e.g. mandate lifecycle).

**Source of truth:** The contract registry is the Event types (v1) table in this spec, not "grep in code". Code that emits a type string not listed in the registry is a process breach; reviewers should require "where is the registry row?".

### 4.2 Event types (v1)

This table lists event types for Assay Evidence Spec v1.x (bundle schema_version 1).

**Stable rows MUST link to a concrete payload section (no "implied"). Types without such a section MUST remain experimental.**

**Test coverage MUST reference at least one concrete test identifier (suite::testname) or generator (generate_fixture) that demonstrably emits/verifies the type.**

| Event type | Status | Description | Payload contract | Test coverage |
|------------|--------|-------------|-------------------|---------------|
| assay.profile.started | stable | Run context start | [ADR-006 §3.A](../architecture/ADR-006-Evidence-Contract.md#payload-assay-profile-started) | verify_strict_test::test_profile_started_stable_payload_conformance |
| assay.profile.finished | stable | Run context end | [ADR-006 §3.A](../architecture/ADR-006-Evidence-Contract.md#payload-assay-profile-finished) | verify_strict_test::test_profile_finished_stable_payload_conformance |
| assay.fs.access | stable | Filesystem activity (generalized) | [ADR-006 §3.D](../architecture/ADR-006-Evidence-Contract.md#payload-assay-fs-access) | verify_strict_test::test_fs_access_stable_payload_conformance |
| assay.net.connect | experimental | Network connection | ADR-006 (no §anchor yet) — add payload section before stable | generate_fixture, evidence diff_test, lint |
| assay.process.exec | experimental | Process execution | ADR-006 (no §anchor yet) — add payload section before stable | generate_fixture, evidence diff_test |
| assay.mcp.session.context.v1 | stable | Opt-in wrap startup context; separate companion file | [ADR-006 §3](../architecture/ADR-006-Evidence-Contract.md#payload-assay-mcp-session-context) | assay-cli::mcp_session_context::context_distinguishes_mode_and_argv_without_changing_decisions (producer payload and bundle round-trip) |
| assay.mcp.session.stop.v1 | experimental | Opt-in separate termination and decision-writer accounting; not execution proof | [Session stop](../guides/mcp-session-stop.md) | assay-cli::mcp_session_stop (producer and failure-path tests) |
| assay.tool.decision | stable | Policy enforcement decision | [ADR-006 §3.B](../architecture/ADR-006-Evidence-Contract.md#payload-assay-tool-decision) | verify_strict_test::test_tool_decision_stable_payload_conformance |
| assay.env.filtered | stable | Env filtering | [ADR-006 §3.E](../architecture/ADR-006-Evidence-Contract.md#payload-assay-env-filtered) | verify_strict_test::test_env_filtered_stable_payload_conformance |
| assay.mandate.v1 | stable | Mandate content | [SPEC-Mandate-v1](../architecture/SPEC-Mandate-v1.md) | mandate golden/crypto vectors |
| assay.mandate.used.v1 | stable | Mandate used lifecycle | SPEC-Mandate-v1 | mandate events tests |
| assay.mandate.revoked.v1 | stable | Mandate revoked lifecycle | SPEC-Mandate-v1 | mandate events tests |
| assay.sandbox.degraded | stable | Operational integrity | [ADR-006 §3.C](../architecture/ADR-006-Evidence-Contract.md#payload-assay-sandbox-degraded) | verify_strict_test::test_sandbox_degraded_stable_payload_conformance |
| assay.sandbox.summary | experimental | Command and counts of one `assay sandbox --bundle` run. Its payload was corrected once: see [version history](#7-version-history), 2026-12-24 | [ADR-006 §3](../architecture/ADR-006-Evidence-Contract.md#payload-assay-sandbox-summary) | assay-cli::command_arguments_not_shown::the_sandbox_bundle_holds_a_digest_instead_of_the_arguments (producer payload and bundle verification) |
| assay.sandbox.exec | experimental | Program that one `assay sandbox --bundle` run started | [ADR-006 §3](../architecture/ADR-006-Evidence-Contract.md#payload-assay-sandbox-exec) | assay-cli::sandbox_coverage_claims::a_run_names_the_program_it_started_and_not_a_complete_list (producer payload and bundle verification) |
| assay.sandbox.fs | test-only | Injected filesystem operation; no released build writes it | [ADR-006 §3](../architecture/ADR-006-Evidence-Contract.md#payload-assay-sandbox-fs) | assay-cli sandbox::bundle::tests::emit_bundle_produces_a_verifiable_bundle |
| assay.coding_agent.evidence_pack.v0 | experimental | Per surface what one coding-agent run did and whether anyone watched | [ADR-006 §3](../architecture/ADR-006-Evidence-Contract.md#payload-assay-coding-agent-evidence-pack) | assay-cli::sandbox_coverage_claims (producer payload and bundle verification) |
| assay.receipt.promptfoo.assertion_component.v1 | experimental | Promptfoo CLI JSONL assertion component receipt | [PLAN-P31 §5-§6](../architecture/PLAN-P31-PROMPTFOO-JSONL-COMPONENT-RESULT-RECEIPT-IMPORT-2026q2.md#5-receipt-v1-thesis) | promptfoo_jsonl::tests::import_writes_verifiable_bundle_without_raw_payloads |
| assay.receipt.mastra.score_event.v1 | experimental | Mastra ScoreEvent-derived score receipt | [PLAN-P14c §6](../architecture/PLAN-P14C-MASTRA-SCOREEVENT-RECEIPT-IMPORT-2026q2.md#6-v1-receipt-payload) | mastra_score_event::tests::import_writes_verifiable_score_event_bundle |
| assay.receipt.openfeature.evaluation_details.v1 | experimental | OpenFeature boolean EvaluationDetails decision receipt | [PLAN-P41 §5-§6](../architecture/PLAN-P41-OPENFEATURE-EVALUATION-DETAILS-DECISION-RECEIPT-IMPORT-2026q2.md#5-receipt-v1-thesis) | openfeature_details::tests::import_writes_verifiable_boolean_decision_bundle |
| assay.receipt.cyclonedx.mlbom_model_component.v1 | experimental | CycloneDX ML-BOM model component inventory receipt | [PLAN-P43 §5-§6](../architecture/PLAN-P43-CYCLONEDX-MLBOM-MODEL-COMPONENT-RECEIPT-IMPORT-2026q2.md#5-receipt-v1-thesis) | cyclonedx_mlbom_model::tests::import_writes_verifiable_model_component_bundle_without_bodies |

## 5. Deprecation policy

- **Announcement:** In release notes and in this spec (version history or a dedicated "Deprecations" subsection).
- **Window:** At least 2 minor releases or 6 months, whichever is longer, before removal or breaking change. Security fixes may shorten the window when necessary; breaking changes still require a new spec or container version and migration notes. Security fixes may tighten validation, but MUST NOT silently ignore invalid events.
- **Release discipline (SemVer):** Deprecations MUST ship in a minor release (not a patch). Removals only in a major Assay Evidence Spec version (e.g. v2) or a new bundle schema_version, with explicit migration notes.
- **Marking:** Documented in this spec and release notes. Optional: schema or type-level annotation in code/docs.
- **Removal:** Only in a new major spec version (e.g. v2) or new bundle schema_version, with explicit migration notes.
- **Migration notes:** Required for any breaking change; must describe how to migrate from deprecated to supported form.

**Canonicalization and hashing (freeze):** Canonicalization (e.g. JCS / RFC 8785) is used so that content hashes and signing are deterministic and reproducible across implementations. If canonicalization is used for signing or digests, it MUST follow the project’s chosen scheme (JCS for v1) and be versioned if changed. Content hash algorithm and encoding MUST be stable for v1 (e.g. SHA-256, lowercase hex). Any change requires a version bump and migration notes. See ADR-007.

## 6. Golden fixtures contract

The following fixtures are normative. Consumers (verify, lint, explore, and CI) MUST pass the checks referenced below against these fixtures.

**Container golden vs event golden:** *Container golden* covers tar layout, manifest schema, file hashes, and entry ordering. *Event golden* covers CloudEvents envelope and payload semantics (required attributes, types, content hashes). Both are part of the normative contract; fixtures may target one or both.

**Container determinism (tar.gz):** For reproducible “container golden” builds the canonical writer MUST normalize so output is platform-independent: tar entry ordering fixed (e.g. manifest.json first, then events.ndjson); tar header uid, gid, uname, gname, mtime (e.g. 0 / epoch); gzip mtime and OS byte (e.g. mtime=0, OS=255 “unknown”). Other implementations SHOULD do the same for byte-identical compatibility. determinism_test pins the container hash for the canonical writer output; implementations that produce different tar/gzip header bytes are not byte-for-byte compatible with that pinned output. They may still be semantically compatible (verify passes), but are not deterministic-identical to the canonical writer output.

**Determinism goldens vs smoke goldens (do not conflate):**
- **Determinism goldens (pinned hashes):** The pinned hashes in `determinism_test.rs` apply to a bundle *generated inside that test* (in-memory), not to the file `test-bundle.tar.gz`. Updating “pinned hashes” means updating the assertions in `test_golden_hash` after changing the writer or event format.
- **Smoke goldens (file fixtures):** `test-bundle.tar.gz` is a separate file fixture used to verify layout, verify, lint, and explore; it uses a different event set (from `generate_fixture`). Regenerating `test-bundle.tar.gz` does not change the determinism_test pinned values.

**What is pinned (exact inputs):** (1) SHA-256 of the manifest.json bytes as stored in the tar; (2) SHA-256 of the events.ndjson bytes (UTF-8, one event per line, newline `\n`); (3) SHA-256 of the entire compressed tar.gz. Event-level content hashes use JCS (RFC 8785) canonicalization for the v1 content-hash input: `specversion`, `type`, `datacontenttype`, optional `subject`, and `data`. They do not cover the full CloudEvents envelope. JCS is the norm for deterministic hashing and signing in v1; implementations that hash different normalized bytes are not compatible.

| Fixture | Purpose | Location | Determinism | Tests / consumers |
|---------|---------|----------|-------------|-------------------|
| test-bundle.tar.gz | Smoke: layout, verify, lint, explore | [tests/fixtures/evidence/](../../tests/fixtures/evidence/) | Generated by generate_fixture (see [fixture README](../../tests/fixtures/evidence/README.md)) | CI (action-v2-test, action-tests), verify_strict_test, lint |
| minimal | Single event, single type | In-memory in tests | In-memory or generated | verify_strict_test, lint_test create_golden_bundle |
| unknown optional fields | Event with extra optional fields; enforces compat promise | Normative (see [fixture README](../../tests/fixtures/evidence/README.md)) | Generated | **Contract:** verify MUST accept an event with extra unknown top-level and payload keys. A conformance test MUST exist; a dedicated on-disk fixture file is OPTIONAL. |
| invalid | Fail-closed: bad digest, malformed JSON, duplicate keys | In-memory / test constructs | N/A | bundle_security_test, verify_strict_test, payload_type_confusion_test |

**Required conformance tests (stable IDs):** Implementations and downstream consumers may reference these test IDs for assay-evidence-v1 conformance. MUST pass at least:

| Stable test ID | Purpose |
|----------------|---------|
| `test_verify_accepts_unknown_optional_fields` | Unknown fields compat: verify accepts event with extra keys |
| `test_verifier_rejects_missing_content_hash_raw_tar` | Security: content_hash required |
| `test_golden_hash` | Pinned format determinism (manifest, events, container hashes) |
| `bundle_security_test` (suite) | Duplicate keys, invalid Unicode reject |
| Lint/explore tests using smoke fixture | Layout, verify, lint, explore |

These IDs are stable; if a test is renamed, maintain a compatibility alias (e.g. old test name as wrapper) or document the change in the spec version history. See [Codebase verification](./EVIDENCE-CONTRACT-v1-VERIFICATION.md). Test names live in `crates/assay-evidence/tests/` (verify_strict_test.rs, determinism_test.rs, bundle_security_test.rs).

**Regeneration (reproducible-by-default):** For test-bundle.tar.gz, run `cargo test -p assay-evidence --test generate_fixture -- --ignored --nocapture` from the workspace root. Use the same Rust/toolchain and crate features as CI. **Pinned-hash assertions (exact location):** `crates/assay-evidence/tests/determinism_test.rs`, test `test_golden_hash`. Search for the three `assert_eq!` that compare `hash_bytes(&manifest)`, `hash_bytes(&events)`, and `_container_hash` to hex strings; those are the pinned values. After any change to the writer or event format, regenerate and update those assertions. See the [fixture README](../../tests/fixtures/evidence/README.md) for toolchain and hash locations.

## 7. Version history

| schema_version (bundle) | Date   | Changes |
|-------------------------|--------|---------|
| 1                        | 2026-01| Initial: manifest schema, events.ndjson, CloudEvents envelope per ADR-006/007. |
| 1                        | 2026-02| Contract freeze: this spec (compat matrix, evolution rules, deprecation, golden fixtures). |
| 1                        | 2026-02| New event types policy (§4.1): no new type without registry + schema + conformance test; Event types (v1) registry table (§4.2); §2 normative rule clarified (schema_version 1 + v1.0 baseline; verify MAY v1.x, pack MAY exact 1.0). |
| 1                        | 2026-04| Tightened version-axis naming (`CE_SPECVERSION` vs `ASSAY_EVIDENCE_SPEC_VERSION`), stable event registry anchors, canonical-writer determinism language, content-hash input scope, and experimental receipt-type emission posture. |
| 1                        | 2026-04| Added optional `policy_snapshot_*` fields on stable `assay.tool.decision` payloads for P56a policy snapshot digest visibility; this is additive, visibility-only, and projects the existing `policy_digest` without adding policy truth. |
| 1                        | 2026-04| Added optional atomic `tool_definition_*` fields on stable `assay.tool.decision` payloads for P56b bounded MCP `tools/list` tool-definition digest visibility; this is additive, visibility-only, and does not add tool safety, signature, signer, registry, or implementation-truth claims. |
| 1 | 2026-10-20 | Added stable `assay.mcp.session.context.v1` for opt-in startup context in a separate file. Existing decision-log and payload meanings are unchanged. |
| 1 | 2026-11-30 | Clarified that unknown `manifest.json` keys fall under §4's unknown-field rule: verify accepts them, and the reference implementation names them as unverified in `verify` and `show`. No bundle is accepted or refused differently. |
| 1 | 2026-12-24 | Registered `assay.sandbox.summary` as experimental, with a corrected payload. `assay sandbox --bundle` wrote this type before it was in the registry. Up to Assay 9.1.0, `command` held the program and every argument, although ADR-006 §2 asks for arguments to be generalized and for tokens to be dropped. From the next release `command` leaves the arguments out, and the new optional `args_digest` keeps runs with other arguments apart. This changes what an existing field holds. The type string stays for this one correction, because released verifiers refuse an incident package that holds an unknown event type. It is not a precedent: for a registered type §4 applies in full. To tell the two apart: Assay writes `args_digest` in every event of this type from then on, and 9.1.0 and earlier never wrote it. Migration: a reader that needs the arguments has to get them where the command is started, and can compare them with `args_digest`. |
| 1 | 2026-12-25 | Registered `assay.sandbox.exec` and `assay.coding_agent.evidence_pack.v0` as experimental and `assay.sandbox.fs` as test-only. `assay sandbox --bundle` wrote the first two before they were in the registry. It also claimed more in the pack than it knew: in Assay 4.0.0 to 9.1.0 `coverage.files` and `coverage.commands` said `observed` (`partial` after a containment degradation), although nothing recorded file access and only the started program was known. From the next release they say `absent` and `partial`. The payload shape and the meaning of the values are unchanged; the producer now picks the value that was always the right one. Migration: a reader of an older sandbox bundle must not take an empty `files_changed` as proof that no file changed, nor `commands_executed` as a complete list. |

## 8. Normative checklist (summary)

Before treating this document as normative, confirm:

- **Terminologie:** CloudEvents `specversion` vs Assay Evidence Spec are clearly separated; new code uses `CE_SPECVERSION` and `ASSAY_EVIDENCE_SPEC_VERSION` rather than conflating the axes.
- **Unknown keys:** Verify MUST accept unknown keys unless one of the closed list applies (duplicate keys, invalid UTF-8/surrogate, size/count/decompression limits); no other reject reason for “unknown” alone.
- **v1.x additive-only:** In v1, bundle schema_version remains 1; Assay Evidence Spec minor (v1.1, v1.2) contains only additive changes; breaking ⇒ v2 or schema_version bump.
- **Deprecations:** Deprecations ship in a minor release; removals only in a major spec or new schema_version.
- **Container determinism:** Canonical writer MUST normalize tar/gzip headers; determinism_test pins container hash for that output.
- **Fixture regen:** Pinned-hash locations are exactly named (see §6: `determinism_test.rs`, test `test_golden_hash`, three `assert_eq!` hex values).
- **New event types (§4.1):** No new type without registry row + payload contract (concrete section for stable) + conformance test (verify + assaycontenthash content-hash-input invariant). Stable rows no "implied"; experimental/test-only temporary until full bar; promotion in version history.

## 9. References

- [ADR-006 Evidence Contract](../architecture/ADR-006-Evidence-Contract.md)
- [ADR-007 Deterministic Provenance](../architecture/ADR-007-Deterministic-Provenance.md)
- [SPEC-Pack-Engine-v1](../architecture/SPEC-Pack-Engine-v1.md)
- [SPEC-Replay-Bundle-v1](../architecture/SPEC-Replay-Bundle-v1.md)
- [Evidence fixture README](../../tests/fixtures/evidence/README.md)
- [Codebase verification](./EVIDENCE-CONTRACT-v1-VERIFICATION.md)
- RFC 2119 (MUST/SHOULD/MAY); SemVer 2.0.0; CloudEvents v1.x; RFC 8785 (JCS).
