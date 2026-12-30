pub mod attestation;
pub mod bundle;
pub mod coding_agent;
pub mod coverage_attestation;
pub mod crypto;
pub mod delegated_exec;
pub mod denial_marker;
pub mod diff;
pub mod g3_authorization_context;
pub mod incident_package;
pub mod json_strict;
pub mod lint;
pub mod mandate;
pub mod ndjson;
pub mod runner_archive;
pub mod sanitize;
pub mod store;
pub mod trust_basis;
pub mod trust_card;
pub mod types;

// Convenience re-exports
pub use bundle::{
    verify_bundle, verify_bundle_with_limits, AlgorithmMeta, BundleInfo, BundleReader,
    BundleWriter, ErrorClass, ErrorCode, FileMeta, Manifest, VerifyError, VerifyLimits,
    VerifyLimitsOverrides, VerifyResult,
};
pub use coding_agent::{
    coding_agent_claim_ceiling, coding_agent_claim_decision, coding_agent_evidence_event,
    coding_agent_weakest_ceiling, session_coverage_declared_depth, session_finding_claim_decision,
    CodingAgentClaimCeiling, CodingAgentClaimDecision, CodingAgentClaimKind, CodingAgentCoverage,
    CodingAgentCoverageGap, CodingAgentCoverageReport, CodingAgentCoverageState,
    CodingAgentDeclaredScope, CodingAgentEvidencePayload, CodingAgentGateDecision,
    CodingAgentNetworkPolicy, CodingAgentObservedEffects, CodingAgentSourceClass,
    CodingAgentWeakestCeiling, CODING_AGENT_EVIDENCE_EVENT_TYPE, CODING_AGENT_EVIDENCE_SOURCE,
};
pub use coverage_attestation::{
    cap1_claim_decision, cap1_claim_decision_with, verify_cap1_conformance, verify_cap1_document,
    verify_cap1_rules, verify_cap1_rules_with, Cap1AbsenceAssertion, Cap1AdmissionLimits,
    Cap1Basis, Cap1BasisKind, Cap1ClaimDecision, Cap1Conformance, Cap1Digest, Cap1Disposition,
    Cap1Document, Cap1Draft, Cap1Finding, Cap1Gap, Cap1Integrity, Cap1NormativeRule, Cap1Producer,
    Cap1Refusal, Cap1RelyingPartyContext, Cap1Rule, Cap1Stage, Cap1Stratum, Cap1Subject,
    Cap1SyntaxFault, Cap1Unexamined, CAP1_SCHEMA_JSON, CAP1_SCHEMA_SHA256, CAP1_SCHEMA_SOURCE,
};
pub use delegated_exec::{delegated_exec_observation_event, DELEGATED_EXEC_OBSERVATION_SCHEMA};
pub use denial_marker::{
    bindable_denial_marker, classify_denial_marker, BindableDenialMarker, DenialMarkerVersion,
    DENIED_CALL_OBSERVATION_V0, DENIED_CALL_OBSERVATION_V1, PROXY_DENIED_V0, PROXY_DENIED_V1,
    PROXY_ORIGIN,
};
pub use incident_package::{
    prepare_verified_incident_package, read_incident_container, verify_incident_package,
    verify_incident_package_file, ContainerMember, ContextApplicability, ContextExpectation,
    ContextInput, ContextInvocation, ContextLimits, ContextWindow, IncidentContainer,
    IncidentExpectation, IncidentOutcome, IncidentPrepareSource, IncidentReason,
    IncidentVerifyReport, PackageRef, INCIDENT_VERIFY_SCHEMA_V1, NON_CLAIMS_DEFAULT,
};
pub use lint::packs::{load_pack, load_packs, LoadedPack, PackError, PackSource};
pub use ndjson::{read_events, write_events, NdjsonEvents};
pub use store::config::{resolve_store_url, StoreConfig};
pub use store::{
    BundleMeta, BundleStore, ObjectStoreBundleStore, StoreError, StoreSpec, StoreStatus,
};
pub use trust_basis::{
    diff_trust_basis, duplicate_trust_basis_claim_ids, generate_trust_basis,
    to_canonical_json_bytes, TrustBasis, TrustBasisClaim, TrustBasisClaimLevelDiff,
    TrustBasisClaimMetadataDiff, TrustBasisClaimPresenceDiff, TrustBasisDiffClass,
    TrustBasisDiffReport, TrustBasisDiffSummary, TrustBasisOptions, TrustClaimBoundary,
    TrustClaimId, TrustClaimLevel, TrustClaimSource, TRUST_BASIS_DIFF_SCHEMA,
};
pub use trust_card::{
    trust_basis_to_trust_card, trust_card_to_canonical_json_bytes, trust_card_to_html,
    trust_card_to_markdown, TrustCard, TRUST_CARD_NON_GOALS, TRUST_CARD_NOTE_EMPTY_PLACEHOLDER,
    TRUST_CARD_SCHEMA_VERSION,
};
pub use types::{
    Envelope, EvidenceEvent, PayloadSessionCoverage, ProducerMeta, ASSAY_EVIDENCE_SPEC_VERSION,
    CE_SPECVERSION, SESSION_COVERAGE_EVENT_TYPE, SPEC_VERSION,
};

// Re-export bytes for CLI convenience
pub use bytes::Bytes;
