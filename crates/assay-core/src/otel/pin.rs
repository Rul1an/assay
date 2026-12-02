//! One GenAI semantic-convention pin for emit and ingest.
//!
//! A pin is a commit plus the attribute table that commit defines, not a floating version label.
//!
//! The pin is the tag commit of `semantic-conventions-genai` `v0.1.0` (2026-11-21), the
//! repository's first release. Every attribute in that release is Development status, so the pin
//! names the table Assay wrote against, not a Stable compatibility claim. The emit attribute table
//! and the fixture lockfiles are derived from that commit.
//!
//! Assay 8.0 pinned the pre-release commit `434c91dc`. [`require_known_semconv_version`] still
//! accepts it, as `repo@commit` or as the bare commit, so a configuration that names it keeps
//! validating. It does not select the attribute table: emit, the projection and the ingest always
//! use [`GENAI_SEMCONV_PIN`]. The one place the configured revision appears in telemetry is the
//! tracing client's `assay.semconv.genai` span field, which echoes the configured string as it did
//! in 8.0.
//!
//! That is honest because every `gen_ai.*` name Assay emits has the same standing in both
//! revisions' tables: defined in both, or, like the tracing client's retired `gen_ai.prompt`
//! (written only in `redacted_inline` capture mode), in neither. The release dropped four names
//! from the pre-release table (`gen_ai.prompt.variable`, `gen_ai.token.type`,
//! `gen_ai.usage.cache_creation.input_tokens`, `gen_ai.workflow.name`), and Assay emits none of
//! them. The emit lockfile keeps both tables, and `tests/otel_pin_parity.rs` checks each emitted
//! name against both. The MCP ingest still reads the pre-release name `rpc.response.status_code`
//! beside the release name `rpc.status_code`, because producers written against the earlier
//! revision emit it.

/// Repository and commit Assay's emit and ingest surfaces share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemconvPin {
    pub repo: &'static str,
    pub commit: &'static str,
    /// Upstream README still lists the schema URL as TODO.
    pub schema_url: Option<&'static str>,
}

/// `repo@commit` form. The ingest lockfile `upstream_sources[type=semconv].commit`
/// is the suffix after `@`.
pub const GENAI_SEMCONV_PIN: &str =
    "open-telemetry/semantic-conventions-genai@d0e74ba6c48bcc4ded473b1828a8212f06b23753";

/// The pre-release revision Assay 8.0 pinned. A configuration may still name it; it does not
/// select the attribute table (see the module documentation).
const PRERELEASE_PIN: &str =
    "open-telemetry/semantic-conventions-genai@434c91dcc34ed038e3048c07720ddfed2c6bddfc";

/// Every revision a configuration may name: the pin, then the accepted prior revision.
const ACCEPTED_PINS: [&str; 2] = [GENAI_SEMCONV_PIN, PRERELEASE_PIN];

pub const ATTR_PROVIDER_NAME: &str = "gen_ai.provider.name";
pub const ATTR_OPERATION_NAME: &str = "gen_ai.operation.name";
pub const ATTR_TOOL_NAME: &str = "gen_ai.tool.name";
pub const PROVIDER_ASSAY: &str = "assay";

/// Retired GenAI system attribute. Named here so the `otel::semconv`
/// facade cannot invent a second string. Emit and ingest write [`ATTR_PROVIDER_NAME`].
pub const ATTR_SYSTEM: &str = "gen_ai.system";
pub const ATTR_REQUEST_MODEL: &str = "gen_ai.request.model";
pub const ATTR_REQUEST_TEMPERATURE: &str = "gen_ai.request.temperature";
pub const ATTR_REQUEST_TOP_P: &str = "gen_ai.request.top_p";
pub const ATTR_USAGE_INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";
pub const ATTR_USAGE_OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";
pub const ATTR_RESPONSE_FINISH_REASONS: &str = "gen_ai.response.finish_reasons";
pub const ATTR_RESPONSE_ID: &str = "gen_ai.response.id";
pub const ATTR_RESPONSE_MODEL: &str = "gen_ai.response.model";
pub const ATTR_PROMPT: &str = "gen_ai.prompt";
pub const ATTR_COMPLETION: &str = "gen_ai.completion";

fn split_pin(pin: &'static str) -> (&'static str, &'static str) {
    pin.split_once('@').expect("a semconv pin is repo@commit")
}

/// Split [`GENAI_SEMCONV_PIN`] into repo and commit. One string, derived fields.
pub fn genai_semconv() -> SemconvPin {
    let (repo, commit) = split_pin(GENAI_SEMCONV_PIN);
    SemconvPin {
        repo,
        commit,
        schema_url: None,
    }
}

/// Unknown version fails closed. There is no silent fallback to 1.28.0.
///
/// Accepts [`GENAI_SEMCONV_PIN`] and the pre-release revision Assay 8.0 pinned, each as
/// `repo@commit` or as the bare commit, compared exactly. Naming the pre-release revision keeps an
/// 8.0 configuration valid; it does not change what emit or ingest use.
pub fn require_known_semconv_version(version: &str) -> Result<(), String> {
    let known = ACCEPTED_PINS.into_iter().any(|pin| {
        let (_, commit) = split_pin(pin);
        version == pin || version == commit
    });
    if known {
        Ok(())
    } else {
        Err(format!(
            "unknown genai_semconv_version {version:?}; pinned revision is {GENAI_SEMCONV_PIN}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_commit_matches_as_str_suffix() {
        let pin = genai_semconv();
        assert_eq!(GENAI_SEMCONV_PIN, format!("{}@{}", pin.repo, pin.commit));
        assert_eq!(pin.commit.len(), 40);
    }

    /// An accepted prior revision names the same repository as the pin, by full lower-case
    /// commit, and is not the pin itself.
    #[test]
    fn accepted_pins_are_full_commits_of_one_repository() {
        assert_eq!(ACCEPTED_PINS[0], GENAI_SEMCONV_PIN);
        let pin = genai_semconv();
        for accepted in ACCEPTED_PINS {
            let (repo, commit) = split_pin(accepted);
            assert_eq!(repo, pin.repo, "{accepted} names another repository");
            assert_eq!(commit.len(), 40, "{accepted} is not a full commit");
            assert!(
                commit
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                "{accepted} is not a lower-case hex commit"
            );
        }
        assert_ne!(ACCEPTED_PINS[0], ACCEPTED_PINS[1]);
    }
}
