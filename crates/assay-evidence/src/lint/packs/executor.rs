//! Pack executor with collision handling.
//!
//! Executes pack rules against evidence bundles and handles rule collisions
//! according to SPEC-Pack-Engine-v1 collision policy.

use super::checks::{run_check, CheckContext};
use super::loader::{LoadedPack, PackError};
use super::schema::{CheckDefinition, PackKind, PackRule};
use crate::bundle::writer::Manifest;
use crate::lint::{LintFinding, SkippedRule};
use crate::types::EvidenceEvent;
use std::collections::HashMap;

/// Each pack in `packs` once, with the place where it is named first. A later pack with the same name,
/// version and digest is that pack, named again. The digest leaves out the type and the payload of a
/// check that this version does not know, so a pack with such a check must have the same source too.
pub fn distinct_packs(packs: &[LoadedPack]) -> impl Iterator<Item = (usize, &LoadedPack)> {
    let places = packs.iter().enumerate();
    places.filter(|&(at, _)| first_place(packs, at) == at)
}

/// The place where the pack at place `at` is named first.
fn first_place(packs: &[LoadedPack], at: usize) -> usize {
    let pack = &packs[at];
    let mut checks = pack.definition.rules.iter().map(|rule| &rule.check);
    let digest_covers_all = !checks.any(|check| matches!(check, CheckDefinition::Unsupported));
    let same = |earlier: &LoadedPack| {
        earlier.digest == pack.digest
            && earlier.definition.name == pack.definition.name
            && earlier.definition.version == pack.definition.version
            && (digest_covers_all || earlier.source == pack.source)
    };
    packs[..at].iter().position(same).unwrap_or(at)
}

/// The definition that counts for each canonical rule ID, as its place in `packs` and its place in
/// the rules of that pack. When packs hold the same rule, the one that is named last wins
/// (SPEC-Pack-Engine-v1, "Collision Policy"). A pack that is named twice is one pack, so its place is
/// the first one, also when it wins because it is named last. See [`distinct_packs`].
///
/// This is the one answer to that question: what runs, what describes a finding and what a user is
/// told about it must be the same definition. It does not refuse a collision with a compliance pack;
/// [`PackExecutor::new`] does.
pub fn effective_rules(packs: &[LoadedPack]) -> HashMap<String, (usize, usize)> {
    let mut effective: HashMap<String, (usize, usize)> = HashMap::new();
    for (at, pack) in packs.iter().enumerate() {
        let place = first_place(packs, at);
        for (rule_at, rule) in pack.definition.rules.iter().enumerate() {
            effective.insert(pack.canonical_rule_id(&rule.id), (place, rule_at));
        }
    }
    effective
}

/// Pack executor that runs checks from multiple packs.
pub struct PackExecutor {
    /// The packs as they were named, so one that was named twice is in here twice.
    packs: Vec<LoadedPack>,
    /// What [`effective_rules`] says about `packs`.
    effective: HashMap<String, (usize, usize)>,
}

impl PackExecutor {
    /// Create a new pack executor, validating collision policy.
    pub fn new(packs: Vec<LoadedPack>) -> Result<Self, PackError> {
        let mut canonical_to_pack: HashMap<String, (&str, PackKind)> = HashMap::new();

        for (_, pack) in distinct_packs(&packs) {
            for rule in &pack.definition.rules {
                let canonical_id = pack.canonical_rule_id(&rule.id);

                // Check for collision
                if let Some((existing_pack, existing_kind)) = canonical_to_pack.get(&canonical_id) {
                    // For compliance packs, collision is a hard fail
                    if pack.definition.kind == PackKind::Compliance
                        || *existing_kind == PackKind::Compliance
                    {
                        return Err(PackError::ComplianceCollision {
                            rule_id: canonical_id,
                            pack_a: existing_pack.to_string(),
                            pack_b: pack.definition.name.clone(),
                        });
                    }

                    // For non-compliance packs, warn. `effective_rules` picks the definition.
                    tracing::warn!(
                        rule_id = %canonical_id,
                        existing_pack = %existing_pack,
                        new_pack = %pack.definition.name,
                        "Rule collision: using the definition of the pack that is named last"
                    );
                }

                canonical_to_pack
                    .insert(canonical_id, (&pack.definition.name, pack.definition.kind));
            }
        }

        let effective = effective_rules(&packs);
        Ok(Self { packs, effective })
    }

    /// The rules that run, in pack order, each with its pack and its canonical ID.
    fn rules(&self) -> impl Iterator<Item = (&LoadedPack, &PackRule, String)> {
        self.packs
            .iter()
            .enumerate()
            .flat_map(move |(pack_at, pack)| {
                let rules = pack.definition.rules.iter().enumerate();
                rules.filter_map(move |(rule_at, rule)| {
                    let canonical_id = pack.canonical_rule_id(&rule.id);
                    (self.effective.get(&canonical_id) == Some(&(pack_at, rule_at))).then_some((
                        pack,
                        rule,
                        canonical_id,
                    ))
                })
            })
    }

    /// Get the number of unique rules across all packs.
    pub fn rule_count(&self) -> usize {
        self.effective.len()
    }

    /// Get all loaded packs, as they were named. See [`distinct_packs`] for each pack once.
    pub fn packs(&self) -> &[LoadedPack] {
        &self.packs
    }

    /// Check if any pack is a compliance pack.
    pub fn has_compliance_pack(&self) -> bool {
        self.packs
            .iter()
            .any(|p| p.definition.kind == PackKind::Compliance)
    }

    /// Get combined disclaimer for all compliance packs.
    pub fn combined_disclaimer(&self) -> Option<String> {
        let disclaimers: Vec<&str> = distinct_packs(&self.packs)
            .map(|(_, p)| p)
            .filter(|p| p.definition.kind == PackKind::Compliance)
            .filter_map(|p| p.definition.disclaimer.as_deref())
            .collect();

        if disclaimers.is_empty() {
            None
        } else {
            Some(disclaimers.join("\n\n---\n\n"))
        }
    }

    /// Execute all pack rules against the bundle.
    pub fn execute(
        &self,
        events: &[EvidenceEvent],
        manifest: &Manifest,
        bundle_path: &str,
    ) -> Vec<LintFinding> {
        self.execute_reporting(events, manifest, bundle_path).0
    }

    /// [`Self::execute`], also returning the rules the engine skipped, in execution order.
    ///
    /// A skip is recorded only for a rule that actually ran into it: a definition that a later pack
    /// replaced never ran, so it is neither a finding nor a skip.
    pub(crate) fn execute_reporting(
        &self,
        events: &[EvidenceEvent],
        manifest: &Manifest,
        bundle_path: &str,
    ) -> (Vec<LintFinding>, Vec<SkippedRule>) {
        let mut findings = Vec::new();
        let mut skipped = Vec::new();

        for (pack, rule, canonical_id) in self.rules() {
            let ctx = CheckContext {
                events,
                manifest,
                bundle_path,
                pack_name: &pack.definition.name,
                pack_version: &pack.definition.version,
                pack_digest: &pack.digest,
                pack_kind: pack.definition.kind,
            };

            let outcome = run_check(rule, &ctx);
            if let Some(finding) = outcome.result.finding {
                findings.push(finding);
            }
            if let Some(reason) = outcome.skipped {
                skipped.push(SkippedRule {
                    rule_id: canonical_id,
                    reason,
                });
            }
        }

        (findings, skipped)
    }

    /// Execute and truncate results to max_results (lowest severity first).
    pub fn execute_with_limit(
        &self,
        events: &[EvidenceEvent],
        manifest: &Manifest,
        bundle_path: &str,
        max_results: usize,
    ) -> (Vec<LintFinding>, bool, usize) {
        let mut findings = self.execute(events, manifest, bundle_path);

        if findings.len() <= max_results {
            return (findings, false, 0);
        }

        // Sort by severity (highest first), then truncate so lowest severities are dropped first.
        findings.sort_by(|a, b| {
            let a_priority = a.severity.priority();
            let b_priority = b.severity.priority();
            b_priority.cmp(&a_priority)
        });

        // Keep highest-severity results first.
        let truncated_count = findings.len() - max_results;
        findings.truncate(max_results);

        // Re-sort for display (highest severity first)
        findings.sort_by(|a, b| {
            let a_priority = a.severity.priority();
            let b_priority = b.severity.priority();
            b_priority.cmp(&a_priority)
        });

        (findings, true, truncated_count)
    }
}

/// Metadata about pack execution for SARIF output.
#[derive(Debug, Clone)]
pub struct PackExecutionMeta {
    /// Packs that were executed, each one once.
    pub packs: Vec<PackInfo>,
    /// Combined disclaimer (if any compliance packs).
    pub disclaimer: Option<String>,
    /// Whether results were truncated.
    pub truncated: bool,
    /// Number of truncated findings.
    pub truncated_count: usize,
    /// Rule metadata for SARIF (indexed by canonical rule ID).
    pub rule_metadata: std::collections::HashMap<String, PackRuleMetadata>,
    /// Anchor file for global findings (repo-relative path).
    pub anchor_file: Option<String>,
    /// Bundle path (for properties, not location).
    pub bundle_path: Option<String>,
    /// Bundle ID (sha256 digest).
    pub bundle_id: Option<String>,
}

/// Metadata for a single pack rule (for SARIF help text).
#[derive(Debug, Clone)]
pub struct PackRuleMetadata {
    /// Short description (one-line).
    pub description: String,
    /// Full description for SARIF fullDescription.
    pub full_description: String,
    /// Markdown help text (for SARIF help.markdown).
    pub help_markdown: String,
    /// Help URI if available.
    pub help_uri: Option<String>,
    /// Article reference (e.g., "12(2)(c)").
    pub article_ref: Option<String>,
}

/// Information about a single pack.
#[derive(Debug, Clone)]
pub struct PackInfo {
    pub name: String,
    pub version: String,
    pub digest: String,
    pub source_url: Option<String>,
    pub kind: PackKind,
}

impl From<&LoadedPack> for PackInfo {
    fn from(pack: &LoadedPack) -> Self {
        Self {
            name: pack.definition.name.clone(),
            version: pack.definition.version.clone(),
            digest: pack.digest.clone(),
            source_url: pack.definition.source_url.clone(),
            kind: pack.definition.kind,
        }
    }
}

impl PackExecutor {
    /// Build execution metadata for SARIF output.
    pub fn build_meta(
        &self,
        bundle_path: Option<String>,
        bundle_id: Option<String>,
        truncated: bool,
        truncated_count: usize,
    ) -> PackExecutionMeta {
        let packs: Vec<PackInfo> = distinct_packs(&self.packs)
            .map(|(_, pack)| PackInfo::from(pack))
            .collect();
        let disclaimer = self.combined_disclaimer();

        // Collect the metadata of the rules that run
        let mut rule_metadata = std::collections::HashMap::new();
        for (pack, rule, canonical_id) in self.rules() {
            // Generate help_markdown if not provided
            let help_markdown = rule.help_markdown.clone().unwrap_or_else(|| {
                generate_help_markdown(
                    &rule.id,
                    &rule.description,
                    rule.article_ref.as_deref(),
                    pack.definition.disclaimer.as_deref(),
                )
            });

            // Generate full description
            let full_description = rule.description.clone();

            rule_metadata.insert(
                canonical_id,
                PackRuleMetadata {
                    description: rule.description.clone(),
                    full_description,
                    help_markdown,
                    help_uri: pack.definition.source_url.clone(),
                    article_ref: rule.article_ref.clone(),
                },
            );
        }

        // Determine anchor file
        let anchor_file = select_anchor_file(&self.packs);

        PackExecutionMeta {
            packs,
            disclaimer,
            truncated,
            truncated_count,
            rule_metadata,
            anchor_file,
            bundle_path,
            bundle_id,
        }
    }
}

/// Generate help markdown when not provided in pack definition.
fn generate_help_markdown(
    rule_id: &str,
    description: &str,
    article_ref: Option<&str>,
    disclaimer: Option<&str>,
) -> String {
    let mut markdown = format!("## {}\n\n", rule_id);
    markdown.push_str(description);
    markdown.push_str("\n\n");

    if let Some(article) = article_ref {
        markdown.push_str(&format!("**Article Reference:** {}\n\n", article));
    }

    if let Some(disc) = disclaimer {
        markdown.push_str("**Disclaimer:**\n");
        markdown.push_str(disc);
    }

    markdown
}

/// Select anchor file for global findings (deterministic order).
///
/// Order of preference:
/// 1. Pack YAML file in repo (packs/{pack_name}.yaml)
/// 2. Default to first pack's anchor
fn select_anchor_file(packs: &[LoadedPack]) -> Option<String> {
    // Use first pack's file in packs/ directory as anchor
    packs
        .first()
        .map(|pack| format!("packs/{}.yaml", pack.definition.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::packs::schema::{
        CheckDefinition, PackDefinition, PackRequirements, PackRule, Severity,
    };

    fn make_test_pack(name: &str, kind: PackKind, rules: Vec<PackRule>) -> LoadedPack {
        LoadedPack {
            definition: PackDefinition {
                name: name.to_string(),
                version: "1.0.0".to_string(),
                kind,
                description: "Test pack".to_string(),
                author: "Test".to_string(),
                license: "Apache-2.0".to_string(),
                source_url: None,
                disclaimer: if kind == PackKind::Compliance {
                    Some("Test disclaimer".to_string())
                } else {
                    None
                },
                requires: PackRequirements {
                    assay_min_version: ">=0.0.0".to_string(),
                    evidence_schema_version: None,
                },
                rules,
            },
            digest: "sha256:test".to_string(),
            source: super::super::loader::PackSource::BuiltIn("test"),
        }
    }

    fn make_test_rule(id: &str) -> PackRule {
        PackRule {
            id: id.to_string(),
            severity: Severity::Error,
            description: "Test rule".to_string(),
            article_ref: None,
            help_markdown: None,
            check: CheckDefinition::EventCount { min: 1 },
            engine_min_version: None,
            event_types: None,
        }
    }

    #[test]
    fn test_compliance_collision_fails() {
        let pack_a = make_test_pack(
            "pack-a",
            PackKind::Compliance,
            vec![make_test_rule("RULE-001")],
        );
        let mut pack_b = make_test_pack(
            "pack-a", // Same name = same canonical ID
            PackKind::Compliance,
            vec![make_test_rule("RULE-001")],
        );
        pack_b.digest = "sha256:other".to_string(); // Another pack, not the same one twice

        let result = PackExecutor::new(vec![pack_a, pack_b]);
        assert!(result.is_err());
    }

    #[test]
    fn test_security_collision_warns() {
        let pack_a = make_test_pack(
            "pack-a",
            PackKind::Security,
            vec![make_test_rule("RULE-001")],
        );
        let mut pack_b = make_test_pack(
            "pack-a", // Same name
            PackKind::Security,
            vec![make_test_rule("RULE-001")],
        );
        pack_b.digest = "sha256:other".to_string(); // Another pack, not the same one twice

        let result = PackExecutor::new(vec![pack_a, pack_b]);
        assert!(result.is_ok()); // Should succeed with warning
    }

    #[test]
    fn test_different_packs_same_rule_id_allowed() {
        let pack_a = make_test_pack(
            "pack-a",
            PackKind::Compliance,
            vec![make_test_rule("RULE-001")],
        );
        let pack_b = make_test_pack(
            "pack-b", // Different name = different canonical ID
            PackKind::Compliance,
            vec![make_test_rule("RULE-001")],
        );

        // One digest for both, which only a caller that fills it in by hand can make. The names still
        // tell the packs apart, so neither is taken for the other one named again.
        assert_eq!(pack_a.digest, pack_b.digest);
        let mut pack_c = pack_a.clone(); // The same name, another version
        pack_c.definition.version = "2.0.0".to_string();
        let executor = PackExecutor::new(vec![pack_a, pack_b, pack_c]).expect("three packs");
        assert_eq!(executor.rule_count(), 3);
        assert_eq!(distinct_packs(executor.packs()).count(), 3);
    }
}
