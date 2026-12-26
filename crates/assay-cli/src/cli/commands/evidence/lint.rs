use anyhow::{Context, Result};
use assay_evidence::lint::engine::{lint_bundle_with_options, LintOptions};
use assay_evidence::lint::packs::executor::{distinct_packs, effective_rules, PackExecutor};
use assay_evidence::lint::packs::{load_packs, LoadedPack};
use assay_evidence::lint::rules::{RuleDefinition, RULES};
use assay_evidence::lint::sarif::{to_sarif_with_options, SarifOptions};
use assay_evidence::lint::Severity;
use assay_evidence::sanitize::sanitize_terminal_line;
use assay_evidence::VerifyLimits;
use clap::{Args, ValueEnum};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;

use super::report_lines::ReportLines;

/// Default pack when --pack is omitted (ADR-023).
const DEFAULT_PACK: &str = "cicd-starter";

/// The shapes `evidence lint` can emit. A type rather than a string, so the match over it is
/// exhaustive and no spelling can reach it that the parser did not accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LintFormat {
    Json,
    Sarif,
    Text,
}

/// The severity at which a finding gates the run. `None` gates on nothing, which is what a caller
/// that reads the SARIF itself needs; it was documented and shipped for a long time before it was
/// implemented, because a `_` arm reinterpreted it as `Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FailOn {
    Error,
    #[value(alias = "warning")]
    Warn,
    Info,
    None,
}

#[derive(Debug, Args, Clone)]
pub struct LintArgs {
    /// Bundle to lint (omit when using --explain)
    #[arg(value_name = "BUNDLE", required_unless_present = "explain")]
    pub bundle: Option<std::path::PathBuf>,

    /// Output format: json, sarif, or text
    #[arg(long, default_value = "text")]
    pub format: LintFormat,

    /// Fail (exit 1) if findings at or above this severity exist
    #[arg(long, default_value = "error")]
    pub fail_on: FailOn,

    /// Comma-separated pack references (built-in name or file path)
    #[arg(long, value_delimiter = ',')]
    pub pack: Option<Vec<String>>,

    /// Explain a rule and exit. Use the id of a built-in rule (e.g. ASSAY-W001), or the short id (e.g. CICD-003) or canonical id (e.g. cicd-starter@1.0.0:CICD-003) of a rule in a selected pack
    #[arg(long, value_name = "RULE_ID")]
    pub explain: Option<String>,

    /// Maximum results in output (for GitHub SARIF limits)
    #[arg(long, default_value = "500")]
    pub max_results: usize,
}

pub fn cmd_lint(args: LintArgs) -> Result<i32> {
    // --explain: show rule help and exit (no bundle needed)
    if let Some(rule_ref) = &args.explain {
        // The hint of a built-in rule names no pack, so nothing that is loaded in its place may
        // answer to that id: a file with the name of the default pack goes before that pack.
        if args.pack.is_none() {
            if let Some(rule) = built_in_rule(rule_ref) {
                return explain_built_in_rule(rule);
            }
        }
        let packs = match load_packs(&pack_refs(&args.pack)) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Pack loading failed: {}", e);
                return Ok(3);
            }
        };
        // Lint refuses some sets of packs. Nothing in such a set runs, so nothing in it is explained.
        if let Err(e) = PackExecutor::new(packs.clone()) {
            ReportLines::new(std::io::stderr().lock())
                .line(format!("Pack loading failed: {}", e))?;
            return Ok(3);
        }
        return explain_rule(&packs, rule_ref);
    }

    let bundle = args
        .bundle
        .as_ref()
        .expect("bundle required when not --explain");
    let f = File::open(bundle)
        .with_context(|| format!("failed to open bundle {}", bundle.display()))?;

    let limits = VerifyLimits::for_retained_events();

    // Load packs: explicit --pack or default (ADR-023)
    let (packs, is_default_pack) = if let Some(pack_refs) = &args.pack {
        match load_packs(pack_refs) {
            Ok(p) => (p, false),
            Err(e) => {
                eprintln!("Pack loading failed: {}", e);
                return Ok(3); // Exit code 3 = pack error
            }
        }
    } else {
        match load_packs(&[DEFAULT_PACK.to_string()]) {
            Ok(p) => (p, true),
            Err(e) => {
                eprintln!("Default pack loading failed: {}", e);
                return Ok(3);
            }
        }
    };

    let refs = pack_refs(&args.pack);
    let pack_of_rule = pack_of_rule(&refs, &packs);
    let replaced = replaced_rules(&refs, &packs);

    // Build lint options
    let options = LintOptions {
        packs,
        max_results: Some(args.max_results),
        bundle_path: Some(bundle.display().to_string()),
    };

    let result = match lint_bundle_with_options(f, limits, options) {
        Ok(r) => r,
        Err(e) => {
            ReportLines::new(std::io::stderr().lock())
                .line(format!("Verification failed: {}", e))?;
            return Ok(2);
        }
    };

    // After the engine has accepted the packs: it refuses such a pair when one is a compliance pack.
    if !replaced.is_empty() {
        let mut err = ReportLines::new(std::io::stderr().lock());
        for line in replaced {
            err.line(line)?;
        }
    }

    let report = &result.report;
    let pack_meta = &result.pack_meta;

    match args.format {
        LintFormat::Json => {
            // Add disclaimer to JSON output for compliance packs
            let mut json_report = serde_json::to_value(report)?;
            if let Some(meta) = pack_meta {
                if let Some(disclaimer) = &meta.disclaimer {
                    json_report
                        .as_object_mut()
                        .unwrap()
                        .insert("disclaimer".into(), serde_json::json!(disclaimer));
                }
                if meta.truncated {
                    json_report
                        .as_object_mut()
                        .unwrap()
                        .insert("truncated".into(), serde_json::json!(true));
                    json_report.as_object_mut().unwrap().insert(
                        "truncated_count".into(),
                        serde_json::json!(meta.truncated_count),
                    );
                }
            }
            println!("{}", serde_json::to_string_pretty(&json_report)?);
        }
        LintFormat::Sarif => {
            #[allow(deprecated)]
            let sarif_options = SarifOptions {
                pack_meta: pack_meta.clone(),
                bundle_path: Some(bundle.display().to_string()),
                working_directory: None, // Deprecated: no longer included in output
            };
            let sarif = to_sarif_with_options(report, sarif_options);
            println!("{}", serde_json::to_string_pretty(&sarif)?);
        }
        LintFormat::Text => {
            // Every line goes through `ReportLines`: the findings quote the bundle (a source, a
            // bundle id), and a quoted string must neither reach the terminal as a control
            // sequence nor add a line of its own.
            let stderr = std::io::stderr();
            let mut out = ReportLines::new(stderr.lock());
            out.line("Assay Evidence Lint")?;
            out.line("===================")?;
            out.line(format!(
                "Bundle: {} (events: {}, verified: {})",
                report.bundle_meta.bundle_id, report.bundle_meta.event_count, report.verified
            ))?;

            // Print pack info
            if let Some(meta) = pack_meta {
                let pack_str = meta
                    .packs
                    .iter()
                    .map(|p| {
                        let suffix = if is_default_pack && p.name == DEFAULT_PACK {
                            " (default)"
                        } else {
                            ""
                        };
                        format!("{}@{}{}", p.name, p.version, suffix)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                out.line(format!("Packs: {}", pack_str))?;
                if is_default_pack {
                    out.line("(Next: add compliance packs — --pack eu-ai-act-baseline or --pack soc2-baseline)")?;
                }

                // Print disclaimer for compliance packs
                if let Some(disclaimer) = &meta.disclaimer {
                    out.blank()?;
                    out.line("⚠️  COMPLIANCE DISCLAIMER")?;
                    out.text(disclaimer)?;
                }

                if meta.truncated {
                    out.blank()?;
                    out.line(format!(
                        "⚠️  Results truncated: {} findings omitted (--max-results {})",
                        meta.truncated_count, args.max_results
                    ))?;
                }
            }

            if !report.skipped_rules.is_empty() {
                out.blank()?;
                out.line(format!(
                    "⚠️  Rules not run: {} (this engine cannot execute them, so they produced no findings)",
                    report.skipped_rules.len()
                ))?;
                for skipped in &report.skipped_rules {
                    out.line(format!("  {}: {}", skipped.rule_id, skipped.reason))?;
                }
            }
            out.blank()?;

            if report.findings.is_empty() {
                out.line("No findings.")?;
            } else {
                for finding in &report.findings {
                    let loc_str = match &finding.location {
                        Some(loc) => format!("seq:{} line:{}", loc.seq, loc.line),
                        None => "global".into(),
                    };

                    // Extract article_ref from tags if present
                    let article_ref = finding
                        .tags
                        .iter()
                        .find(|t| t.starts_with("article_ref:"))
                        .map(|t| t.strip_prefix("article_ref:").unwrap_or(""));

                    if let Some(ref_) = article_ref {
                        out.line(format!(
                            "[{}] {} ({}) {} [Article {}]",
                            finding.severity, finding.rule_id, loc_str, finding.message, ref_
                        ))?;
                    } else {
                        out.line(format!(
                            "[{}] {} ({}) {}",
                            finding.severity, finding.rule_id, loc_str, finding.message
                        ))?;
                    }
                    if let Some(command) = explain_command(&finding.rule_id, &pack_of_rule) {
                        out.line(format!("  Hint: run `{}`", command))?;
                    }
                }
                out.blank()?;
                out.line(format!(
                    "Summary: {} total ({} errors, {} warnings, {} info)",
                    report.summary.total,
                    report.summary.errors,
                    report.summary.warnings,
                    report.summary.infos
                ))?;
            }
        }
    }

    // Exit codes: 0 = no findings at/above threshold, 1 = findings found, 2 = verification failure, 3 = pack error
    match gate_threshold(args.fail_on) {
        Some(t) if report.has_findings_at_or_above(&t) => Ok(1),
        _ => Ok(0),
    }
}

/// The severity at which a finding gates the run, or `None` when no finding does.
///
/// `none` exists because a caller that reads the SARIF itself needs a non-zero exit to mean a pack
/// or runtime fault rather than a policy finding. `assay-action` asks for it with a hard-coded
/// `--fail-on none` at `action.yml:888`, and it was never implemented: the old match sent it to
/// `_ => Severity::Error`, gating on exactly the findings the caller had asked to ignore.
///
/// The action input also called `fail_on` used to be a different thing, implemented in a bash
/// `case` that never reached this flag and had no default arm, so any value it did not recognize
/// gated nothing. It now forwards the input here unmodified, which makes this function the only
/// definition of the threshold vocabulary on either side of that boundary.
///
/// The value parser on `--fail-on` decides what reaches this function, so an unrecognized value is
/// rejected before the command runs and never arrives here.
fn gate_threshold(fail_on: FailOn) -> Option<Severity> {
    match fail_on {
        FailOn::None => None,
        FailOn::Warn => Some(Severity::Warn),
        FailOn::Info => Some(Severity::Info),
        FailOn::Error => Some(Severity::Error),
    }
}

/// The packs to load: the ones `--pack` names, or the default one.
fn pack_refs(pack: &Option<Vec<String>>) -> Vec<String> {
    pack.clone()
        .unwrap_or_else(|| vec![DEFAULT_PACK.to_string()])
}

/// The `--pack` value that the definition of each pack rule was loaded with, by canonical id.
/// `load_packs` returns one pack per value, in order.
fn pack_of_rule(refs: &[String], packs: &[LoadedPack]) -> HashMap<String, String> {
    effective_rules(packs)
        .into_iter()
        .map(|(id, (pack, _))| (id, refs[pack].clone()))
        .collect()
}

/// A warning for each pack that lost rules to a later pack with the same name and version: the order
/// of `--pack` then decides what is checked. A pack that is named twice is one pack here too.
fn replaced_rules(refs: &[String], packs: &[LoadedPack]) -> Vec<String> {
    let effective = effective_rules(packs);
    let mut warnings = Vec::new();
    for (at, pack) in distinct_packs(packs) {
        let mut lost_to = BTreeMap::new();
        for rule in &pack.definition.rules {
            let (winner, _) = effective[&pack.canonical_rule_id(&rule.id)];
            if winner != at {
                *lost_to.entry(winner).or_insert(0) += 1;
            }
        }
        for (winner, count) in lost_to {
            // The winner by the value that made it win: the last one that names it.
            let named_last = packs
                .iter()
                .rposition(|p| p.definition == packs[winner].definition);
            warnings.push(format!(
                "Warning: {} replaces {} rule(s) of {}. Both are {}@{}, and the last pack wins.",
                refs[named_last.unwrap_or(winner)],
                count,
                refs[at],
                pack.definition.name,
                pack.definition.version
            ));
        }
    }
    warnings
}

/// The command that explains the rule of a finding, or `None` when no command can be printed that
/// works as it is printed. It names the pack when `--explain` would not load that pack by itself.
fn explain_command(rule_id: &str, pack_of_rule: &HashMap<String, String>) -> Option<String> {
    let mut command = String::from("assay evidence lint");
    if let Some(reference) = pack_of_rule.get(rule_id).filter(|r| *r != DEFAULT_PACK) {
        command.push_str(" --pack ");
        command.push_str(&shell_word(reference)?);
    }
    command.push_str(" --explain ");
    command.push_str(&shell_word(rule_id)?);
    // The report takes out what a terminal must not get, and an escape sequence can take a closing
    // quote with it. What is left is another command, so it is not printed.
    (sanitize_terminal_line(&command, usize::MAX) == command).then_some(command)
}

/// `word` as a shell reads it back. A pack chooses its rule ids, so an id can hold a space or a
/// command, and a user who pastes the hint must run neither. `None` for a word that starts with `-`,
/// which `assay` would read as an option, and on Windows for a word that starts with `@`, which
/// PowerShell reads as a variable, or that needs quotes: `cmd` and PowerShell do not agree on what a
/// quote is.
fn shell_word(word: &str) -> Option<Cow<'_, str>> {
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || "@:./_-+".contains(c) || (cfg!(windows) && c == '\\')
    };
    if word.starts_with('-') || (cfg!(windows) && word.starts_with('@')) {
        None
    } else if !word.is_empty() && word.chars().all(plain) {
        Some(Cow::Borrowed(word))
    } else if cfg!(windows) {
        None
    } else {
        Some(Cow::Owned(format!("'{}'", word.replace('\'', r"'\''"))))
    }
}

fn built_in_rule(id: &str) -> Option<&'static RuleDefinition> {
    RULES.iter().find(|rule| rule.id == id)
}

/// Print the help of a built-in rule. Its id is all there is to name it by: it belongs to no pack.
fn explain_built_in_rule(rule: &RuleDefinition) -> Result<i32> {
    let mut out = ReportLines::new(std::io::stdout().lock());
    out.line(rule.id)?;
    out.line("Built-in rule, checked with every pack")?;
    out.line(format!("Severity: {:?}", rule.default_severity))?;
    out.blank()?;
    out.text(rule.description)?;
    if let Some(help) = rule.help_uri {
        out.blank()?;
        out.line(format!("What it means and how to fix it: {}", help))?;
    }
    Ok(0)
}

/// Print rule help and exit. Returns Ok(0) on success, Ok(1) if not found or ambiguous.
///
/// The text is the pack author's, and the report sends its reader here. So it goes through
/// [`ReportLines`] as well, and no control sequence in it reaches the terminal.
fn explain_rule(packs: &[LoadedPack], rule_ref: &str) -> Result<i32> {
    let want_canonical = rule_ref.contains('@') && rule_ref.contains(':');
    let effective = effective_rules(packs);
    let mut matches: Vec<(
        &LoadedPack,
        &assay_evidence::lint::packs::schema::PackRule,
        String,
    )> = Vec::new();

    for (pack_at, p) in packs.iter().enumerate() {
        for (rule_at, r) in p.definition.rules.iter().enumerate() {
            let canonical = p.canonical_rule_id(&r.id);
            if effective[&canonical] != (pack_at, rule_at) {
                continue;
            }
            let ok = if want_canonical {
                canonical == rule_ref
            } else {
                r.id == rule_ref || canonical == rule_ref
            };
            if ok {
                matches.push((p, r, canonical));
            }
        }
    }

    let mut err = ReportLines::new(std::io::stderr().lock());
    if matches.is_empty() {
        if let Some(rule) = built_in_rule(rule_ref) {
            return explain_built_in_rule(rule);
        }
        let selected: Vec<&str> = distinct_packs(packs)
            .map(|(_, p)| p.definition.name.as_str())
            .collect();
        err.line(format!(
            "Rule '{}' not found in selected packs ({}) or built-in rules. Select another pack with --pack.",
            rule_ref,
            selected.join(", ")
        ))?;
        return Ok(1);
    }

    if matches.len() > 1 && !want_canonical {
        err.line(format!(
            "Rule '{}' is ambiguous. Specify canonical form:",
            rule_ref
        ))?;
        for (_, _, canonical) in &matches {
            err.line(format!("  --explain {}", canonical))?;
        }
        return Ok(1);
    }

    let (p, r, canonical) = &matches[0];

    let mut out = ReportLines::new(std::io::stdout().lock());
    out.line(canonical)?;
    out.line(format!(
        "Pack: {}@{}",
        p.definition.name, p.definition.version
    ))?;
    out.line(format!("Severity: {:?}", r.severity))?;
    out.blank()?;
    out.text(&r.description)?;

    if let Some(article) = &r.article_ref {
        out.blank()?;
        out.line(format!("Reference: {}", article))?;
    }

    out.blank()?;
    if let Some(help) = &r.help_markdown {
        out.line("---")?;
        out.text(help.trim())?;
        out.blank()?;
    } else {
        out.line("(No additional help text provided.)")?;
    }

    Ok(0)
}

#[cfg(test)]
mod gate_threshold_tests {
    use super::*;

    #[test]
    fn none_gates_on_nothing() {
        assert_eq!(gate_threshold(FailOn::None), None);
    }

    /// Every accepted value must carry its own intent. Before `none` existed it shared a threshold
    /// with `error`, which inverted what the caller asked for.
    #[test]
    fn each_accepted_value_maps_to_its_own_threshold() {
        assert_eq!(gate_threshold(FailOn::Error), Some(Severity::Error));
        assert_eq!(gate_threshold(FailOn::Warn), Some(Severity::Warn));
        assert_eq!(gate_threshold(FailOn::Warn), Some(Severity::Warn));
        assert_eq!(gate_threshold(FailOn::Info), Some(Severity::Info));
        assert_ne!(gate_threshold(FailOn::None), gate_threshold(FailOn::Error));
    }
}
