pub mod reader;
pub mod writer;

// Re-exports for convenience
pub use reader::{BundleInfo, BundleReader};
pub use writer::{
    stream_rules, unrecognised_manifest_keys, verify_bundle, verify_bundle_outcome,
    verify_bundle_outcome_with_limits, verify_bundle_with_limits, AlgorithmMeta, BundleWriter,
    ErrorClass, ErrorCode, FileMeta, Manifest, StreamRule, VerifyError, VerifyLimits,
    VerifyLimitsOverrides, VerifyOutcome, VerifyResult,
};
