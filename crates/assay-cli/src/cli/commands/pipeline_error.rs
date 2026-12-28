use super::reporting::write_error_artifacts;
use super::run_output::reason_code_from_run_error;
use crate::cli::args::posture::{color_enabled, ColorChoice};
use crate::exit_codes::{ExitCodeVersion, ReasonCode};
use assay_core::errors::{Diagnostic, RunError, RunErrorKind};
use std::io::Write;
use std::path::Path;
use std::time::Instant;

pub(crate) enum PipelineError {
    Classified {
        run_error: RunError,
        /// A diagnostic an upstream classifier already produced for this failure.
        ///
        /// Its code has no `ReasonCode` counterpart, so it cannot become the reported
        /// code without giving stderr a code table `run.json` does not share. It is kept
        /// for what it does know -- its context and its fix steps -- which are folded into
        /// the reported diagnostic rather than printed as a second one.
        upstream: Option<Box<Diagnostic>>,
        /// An explicit reason that `into_exit_code` prefers over the kind
        /// mapping. This is the one-mapping rule at the pipeline seam: a new
        /// `RunErrorKind` variant would be a semver major for `assay-core`
        /// (it is `pub` and matched exhaustively downstream), so a condition
        /// with no kind of its own carries its registered code here instead
        /// (#3117, `E_TRACE_UNLOADABLE`).
        reason: Option<ReasonCode>,
    },
    Fatal(anyhow::Error),
}

pub(crate) fn elapsed_ms(start: Instant) -> u64 {
    let ms = start.elapsed().as_millis();
    if ms > u128::from(u64::MAX) {
        u64::MAX
    } else {
        ms as u64
    }
}

/// The `next_step` context for the early-error path.
fn next_step_context(run_error: &RunError, reason: ReasonCode) -> Option<String> {
    if reason == ReasonCode::ETraceUnloadable {
        // One packing function for both channels: `into_exit_code` hands this
        // same string to `write_error_artifacts`, and `diagnostic_for` renders
        // it, so stderr and `run.json` cannot disagree about the detail.
        let path = run_error.path.as_deref().unwrap_or("<trace.jsonl>");
        return Some(match run_error.detail.as_deref() {
            Some(detail) => format!("{path}: {detail}"),
            None => path.to_string(),
        });
    }
    run_error.path.clone()
}

/// Where the operator should go looking, derived from the error kind rather than
/// from the message text.
fn source_for(run_error: &RunError, reason: ReasonCode) -> String {
    if reason == ReasonCode::ETraceUnloadable {
        return "trace".to_string();
    }
    match &run_error.kind {
        RunErrorKind::ConfigParse | RunErrorKind::MissingConfig => "config".to_string(),
        RunErrorKind::TraceNotFound => "trace".to_string(),
        RunErrorKind::InvalidArgs => "cli".to_string(),
        RunErrorKind::ProviderRateLimit
        | RunErrorKind::ProviderTimeout
        | RunErrorKind::ProviderServer
        | RunErrorKind::JudgeUnavailable => run_error
            .provider
            .clone()
            .unwrap_or_else(|| "provider".to_string()),
        RunErrorKind::Network => "network".to_string(),
        RunErrorKind::Other => "unknown".to_string(),
    }
}

/// Build the operator-facing diagnostic from the same `ReasonCode` that goes into
/// `run.json`.
///
/// Both the code and the fix step come from `ReasonCode`: `as_str()` and
/// `next_step()`. That is what keeps stderr and the artifacts from drifting. A
/// second, stderr-only code table would be free to disagree with the one frozen
/// in SPEC-PR-Gate-Outputs-v1.
pub(crate) fn diagnostic_for(run_error: &RunError, reason: ReasonCode) -> Diagnostic {
    let mut context = serde_json::Map::new();

    if let Some(path) = &run_error.path {
        context.insert("path".into(), path.clone().into());
    }
    if let Some(provider) = &run_error.provider {
        context.insert("provider".into(), provider.clone().into());
    }
    if let Some(status) = run_error.status {
        context.insert("status".into(), status.into());
    }
    // Several constructors set `detail` from the same string as `message`
    // (`RunError::config_parse` among them), so echo it only when it adds something.
    if let Some(detail) = &run_error.detail {
        if detail != &run_error.message {
            context.insert("detail".into(), detail.clone().into());
        }
    }
    // Say so when the code came from parsing a message rather than from a typed
    // constructor: it is the difference between a classification and a guess.
    if run_error.legacy_classified {
        context.insert("classified_from".into(), "message".into());
    }

    let step_context = next_step_context(run_error, reason);
    Diagnostic::new(reason.as_str(), run_error.message.clone())
        .with_source(source_for(run_error, reason))
        .with_context(serde_json::Value::Object(context))
        .with_fix_step(reason.next_step(step_context.as_deref()))
}

/// Write the diagnostic to stderr, decorated per the S1 colour rule for the
/// operator-diagnostic sites this flag governs (`run`/`ci`/`watch`/`replay`
/// failures: `--color` flag beats `ASSAY_COLOR` beats `NO_COLOR` beats TTY
/// detection).
///
/// Returns `()`, not `Result`. The exit code is the gate contract; stderr is an
/// affordance for the human reading the log. A closed pipe must not be able to
/// change the former.
pub(crate) fn emit_operator_diagnostic(diagnostic: &Diagnostic, color: ColorChoice) {
    let stderr = std::io::stderr();
    let decorated = color_enabled(color);
    let rendered = if decorated {
        diagnostic.format_terminal()
    } else {
        diagnostic.format_plain()
    };
    // Same rule as the `fatal:` path in main.rs: the layout survives, control sequences do not.
    let rendered = assay_evidence::sanitize::sanitize_terminal_with_limit(&rendered, usize::MAX);
    let _ = stderr.lock().write_all(rendered.as_bytes());
}

/// Fold what an upstream classifier knew into the diagnostic that gets reported.
///
/// The upstream code travels as context rather than as the diagnostic's code: the reported
/// code has to stay the one `run.json` carries, or the two channels start disagreeing about
/// what failed.
fn fold_upstream(mut reported: Diagnostic, upstream: Diagnostic) -> Diagnostic {
    if let Some(target) = reported.context.as_object_mut() {
        if let Some(source) = upstream.context.as_object() {
            for (key, value) in source {
                target.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        target
            .entry("classifier_code".to_string())
            .or_insert_with(|| upstream.code.clone().into());
    }

    for step in upstream.fix_steps {
        if !reported.fix_steps.contains(&step) {
            reported.fix_steps.push(step);
        }
    }

    reported
}

impl PipelineError {
    pub(crate) fn cfg_parse(path: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::Classified {
            run_error: RunError::config_parse(Some(path.into()), msg.into()),
            upstream: None,
            reason: None,
        }
    }

    pub(crate) fn missing_cfg(path: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::Classified {
            run_error: RunError::missing_config(path.into(), msg.into()),
            upstream: None,
            reason: None,
        }
    }

    pub(crate) fn invalid_args(msg: impl Into<String>) -> Self {
        Self::Classified {
            run_error: RunError::invalid_args(msg.into()),
            upstream: None,
            reason: None,
        }
    }

    pub(crate) fn missing_trace_argument(starter: bool) -> Self {
        let message = "config uses model: trace, so --trace-file <PATH> is required";
        let hint = if starter {
            "For the starter example, add --trace-file traces/hello.jsonl"
        } else {
            "Use a trace for this evaluation. To create a separate example, run assay init --preset dev --hello-trace in an empty directory."
        };
        let diagnostic =
            Diagnostic::new(ReasonCode::EInvalidArgs.as_str(), message).with_fix_step(hint);
        Self::Classified {
            run_error: RunError::invalid_args(message),
            upstream: Some(Box::new(diagnostic)),
            reason: None,
        }
    }

    pub(crate) fn from_run_error(run_error: RunError) -> Self {
        Self::Classified {
            run_error,
            upstream: None,
            reason: None,
        }
    }

    /// A trace file that exists but is not a loadable replay trace (#3117).
    ///
    /// The `RunErrorKind` stays `Other`: the kind enum is public API matched
    /// exhaustively downstream, so it cannot grow here. The registered code
    /// travels as the explicit `reason` instead.
    pub(crate) fn trace_unloadable(path: impl Into<String>, detail: impl Into<String>) -> Self {
        let path = path.into();
        let detail = detail.into();
        let message = format!("Trace {path} is not loadable: {detail}");
        Self::Classified {
            run_error: RunError::other(message).with_path(path).with_detail(detail),
            upstream: None,
            reason: Some(ReasonCode::ETraceUnloadable),
        }
    }

    /// A config failure that an upstream classifier already turned into a `Diagnostic`.
    ///
    /// The message is the diagnostic's message, not its rendering. Storing the rendering --
    /// which is what this site used to do -- meant the reported diagnostic framed an already
    /// framed diagnostic, and put a block of terminal output inside a JSON string field.
    pub(crate) fn from_diagnostic(path: impl Into<String>, diag: &Diagnostic) -> Self {
        Self::Classified {
            run_error: RunError::config_parse(Some(path.into()), diag.message.clone()),
            upstream: Some(Box::new(diag.clone())),
            reason: None,
        }
    }

    pub(crate) fn into_exit_code(
        self,
        version: ExitCodeVersion,
        verify_enabled: bool,
        run_json_path: &Path,
        json_stdout: bool,
        color: ColorChoice,
    ) -> anyhow::Result<i32> {
        match self {
            Self::Classified {
                run_error,
                upstream,
                reason,
            } => {
                let reason = reason
                    .or_else(|| reason_code_from_run_error(&run_error))
                    .unwrap_or(ReasonCode::ECfgParse);
                let reported = match upstream {
                    // A specific usage hint replaces generic --help on stderr only.
                    Some(up)
                        if reason == ReasonCode::EInvalidArgs && up.code == reason.as_str() =>
                    {
                        let mut diagnostic = diagnostic_for(&run_error, reason);
                        diagnostic.fix_steps = up.fix_steps;
                        diagnostic
                    }
                    Some(up) => fold_upstream(diagnostic_for(&run_error, reason), *up),
                    None => diagnostic_for(&run_error, reason),
                };
                // Exactly one report per failure. Sites that also printed for themselves
                // produced two, in two different wordings, for one condition.
                emit_operator_diagnostic(&reported, color);
                // Both channels get the same context. `next_step()` interpolates the
                // path, so withholding it here is what made run.json print
                // `<config.yaml>` while stderr named the real file. For the
                // unloadable trace the context is `"<path>: <detail>"`, packed by
                // the same function the diagnostic renders.
                let step_context = next_step_context(&run_error, reason);
                write_error_artifacts(
                    reason,
                    run_error.message.clone(),
                    step_context.as_deref(),
                    version,
                    verify_enabled,
                    run_json_path,
                    json_stdout,
                )
            }
            Self::Fatal(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exit_codes::RunOutcome;

    fn cases() -> Vec<RunError> {
        vec![
            RunError::config_parse(
                Some("assay.yaml".to_string()),
                "mapping values are not allowed here",
            ),
            RunError::missing_config("assay.yaml", "no config file found"),
            RunError::trace_not_found("traces/run.jsonl", "trace file does not exist"),
            RunError::invalid_args("unrecognized flag --nope"),
        ]
    }

    /// Mirrors exactly what `into_exit_code` hands to `write_error_artifacts`, so
    /// these tests fail if the two channels are ever fed different context again.
    fn outcome_as_written(run_error: &RunError, reason: ReasonCode) -> RunOutcome {
        RunOutcome::from_reason(
            reason,
            Some(run_error.message.clone()),
            run_error.path.as_deref(),
        )
    }

    fn recovery_argv(step: &str) -> Vec<String> {
        serde_json::from_str(
            step.strip_prefix("Run argv: ")
                .expect("command recovery must publish JSON argv"),
        )
        .expect("command recovery argv must parse")
    }

    /// The property this issue exists to establish: an operator grepping stderr and
    /// a CI job parsing run.json see the same code for the same failure.
    #[test]
    fn stderr_code_matches_run_json_reason_code() {
        for run_error in cases() {
            let reason =
                reason_code_from_run_error(&run_error).expect("typed constructors classify");
            let diagnostic = diagnostic_for(&run_error, reason);

            assert_eq!(diagnostic.code, reason.as_str());
            assert_eq!(
                diagnostic.code,
                outcome_as_written(&run_error, reason).reason_code
            );
        }
    }

    /// The fix step is not retyped for stderr; it is the one already in run.json.
    ///
    /// This test previously built the expected outcome with `None` for context,
    /// which is what the buggy production path passed, so it compared the bug
    /// against itself and passed while the two channels printed different steps.
    #[test]
    fn fix_step_matches_run_json_next_step() {
        for run_error in cases() {
            let reason = reason_code_from_run_error(&run_error).unwrap();
            let diagnostic = diagnostic_for(&run_error, reason);
            let outcome = outcome_as_written(&run_error, reason);

            assert_eq!(diagnostic.fix_steps, vec![outcome.next_step.unwrap()]);
        }
    }

    /// The two codes that interpolate context must name the real file on both
    /// channels, not the placeholder.
    #[test]
    fn path_bearing_errors_name_the_real_path_on_both_channels() {
        let config = RunError::config_parse(Some("suites/prod.yaml".to_string()), "bad indent");
        let diagnostic = diagnostic_for(&config, ReasonCode::ECfgParse);
        assert_eq!(
            recovery_argv(&diagnostic.fix_steps[0]),
            [
                "assay",
                "doctor",
                "--config=suites/prod.yaml",
                "--format",
                "json"
            ]
        );
        assert_eq!(
            outcome_as_written(&config, ReasonCode::ECfgParse).next_step,
            Some(diagnostic.fix_steps[0].clone())
        );

        let trace = RunError::trace_not_found("traces/run.jsonl", "missing");
        let diagnostic = diagnostic_for(&trace, ReasonCode::ETraceNotFound);
        assert_eq!(
            diagnostic.fix_steps[0],
            "Check trace file exists: traces/run.jsonl"
        );
        assert_eq!(
            outcome_as_written(&trace, ReasonCode::ETraceNotFound).next_step,
            Some(diagnostic.fix_steps[0].clone())
        );
    }

    /// With no path there is nothing to interpolate, and the placeholder is what
    /// both channels should show.
    #[test]
    fn pathless_config_error_falls_back_to_the_placeholder_on_both_channels() {
        let run_error = RunError::config_parse(None, "could not locate a config");
        let diagnostic = diagnostic_for(&run_error, ReasonCode::ECfgParse);
        assert_eq!(
            recovery_argv(&diagnostic.fix_steps[0]),
            [
                "assay",
                "doctor",
                "--config=<config.yaml>",
                "--format",
                "json"
            ]
        );
        assert_eq!(
            outcome_as_written(&run_error, ReasonCode::ECfgParse).next_step,
            Some(diagnostic.fix_steps[0].clone())
        );
    }

    #[test]
    fn config_parse_context_does_not_repeat_the_message() {
        let run_error = RunError::config_parse(
            Some("assay.yaml".to_string()),
            "mapping values are not allowed here",
        );
        // The constructor sets detail == message; the diagnostic must not print both.
        assert_eq!(
            run_error.detail.as_deref(),
            Some(run_error.message.as_str())
        );

        let diagnostic = diagnostic_for(&run_error, ReasonCode::ECfgParse);
        let context = diagnostic.context.as_object().unwrap();
        assert!(!context.contains_key("detail"));
        assert_eq!(context.get("path").unwrap(), "assay.yaml");
        assert_eq!(diagnostic.source, "config");
    }

    #[test]
    fn detail_is_kept_when_it_adds_something() {
        let run_error = RunError::new(RunErrorKind::ConfigParse, "config rejected")
            .with_detail("line 4, column 11");
        let diagnostic = diagnostic_for(&run_error, ReasonCode::ECfgParse);
        assert_eq!(
            diagnostic.context.get("detail").and_then(|v| v.as_str()),
            Some("line 4, column 11")
        );
    }

    #[test]
    fn message_derived_classification_is_marked_as_such() {
        let typed = RunError::invalid_args("unrecognized flag --nope");
        assert!(!typed.legacy_classified);
        let diagnostic = diagnostic_for(&typed, ReasonCode::EInvalidArgs);
        assert!(!diagnostic
            .context
            .as_object()
            .unwrap()
            .contains_key("classified_from"));

        let mut guessed = typed;
        guessed.legacy_classified = true;
        let diagnostic = diagnostic_for(&guessed, ReasonCode::EInvalidArgs);
        assert_eq!(
            diagnostic
                .context
                .get("classified_from")
                .and_then(|v| v.as_str()),
            Some("message")
        );
    }

    #[test]
    fn provider_errors_name_the_provider_as_the_source() {
        let run_error = RunError::new(RunErrorKind::ProviderServer, "upstream 503")
            .with_provider("openai")
            .with_status(503);
        let diagnostic = diagnostic_for(&run_error, ReasonCode::EProvider5xx);
        assert_eq!(diagnostic.source, "openai");
        assert_eq!(
            diagnostic.context.get("status").and_then(|v| v.as_u64()),
            Some(503)
        );
    }

    /// `RunErrorKind::Other` has no reason code, so `into_exit_code` substitutes
    /// `ECfgParse`. That substitution predates this change and already shapes the
    /// exit code and run.json; pinning the stderr line here so #2010 can see what a
    /// unified registry has to improve. `source: unknown` is the honest part.
    #[test]
    fn unclassified_errors_inherit_the_config_parse_fallback() {
        let run_error = RunError::other("something unexpected happened");
        assert!(reason_code_from_run_error(&run_error).is_none());

        let diagnostic = diagnostic_for(&run_error, ReasonCode::ECfgParse);
        assert_eq!(diagnostic.code, "E_CFG_PARSE");
        assert_eq!(diagnostic.source, "unknown");
    }

    /// Non-TTY rendering goes into CI logs, so the code has to lead the line and the
    /// icon has to be gone.
    #[test]
    fn plain_rendering_leads_with_the_code_and_drops_the_icon() {
        let run_error = RunError::config_parse(
            Some("assay.yaml".to_string()),
            "mapping values are not allowed here",
        );
        let rendered = diagnostic_for(&run_error, ReasonCode::ECfgParse).format_plain();
        assert!(rendered.starts_with("[E_CFG_PARSE]"));
        assert!(!rendered.contains('\u{274c}'));
        assert!(!rendered.contains('\u{26a0}'));
    }

    /// A parser quoting a non-ASCII source line must not stop the code from leading
    /// the line, and must not smuggle the icon back in. An `is_ascii` assertion here
    /// would only be testing the fixture.
    #[test]
    fn non_ascii_messages_still_render_plain() {
        let run_error = RunError::config_parse(
            Some("assay.yaml".to_string()),
            "found character '\u{e9}' that cannot start any token",
        );
        let rendered = diagnostic_for(&run_error, ReasonCode::ECfgParse).format_plain();
        assert!(rendered.starts_with("[E_CFG_PARSE]"));
        assert!(!rendered.contains('\u{274c}'));
        assert!(rendered.contains('\u{e9}'), "the message is preserved");
    }

    /// An upstream classifier's knowledge is folded in, not printed as a second diagnostic.
    #[test]
    fn folding_an_upstream_diagnostic_keeps_its_context_and_fix_steps() {
        let run_error =
            RunError::config_parse(Some("assay.yaml".to_string()), "Baseline incompatible");
        let upstream = Diagnostic::new("E_BASE_MISMATCH", "Baseline incompatible")
            .with_context(serde_json::json!({ "raw_error": "schema version 99" }))
            .with_fix_step("Regenerate baseline on main branch");

        let folded = fold_upstream(diagnostic_for(&run_error, ReasonCode::ECfgParse), upstream);

        // The reported code stays the one run.json carries; the classifier's own code
        // travels as context so it is recorded without becoming a second code table.
        assert_eq!(folded.code, "E_CFG_PARSE");
        assert_eq!(folded.context["classifier_code"], "E_BASE_MISMATCH");
        assert_eq!(folded.context["raw_error"], "schema version 99");
        assert!(folded
            .fix_steps
            .iter()
            .any(|s| s.contains("Regenerate baseline")));
        let own_recovery = folded
            .fix_steps
            .iter()
            .find(|step| step.starts_with("Run argv: "))
            .unwrap_or_else(|| {
                panic!(
                    "the reason's own next step survives too: {:?}",
                    folded.fix_steps
                )
            });
        assert_eq!(
            recovery_argv(own_recovery),
            ["assay", "doctor", "--config=assay.yaml", "--format", "json"]
        );

        let rendered = folded.format_plain();
        assert_eq!(
            rendered.matches("Baseline incompatible").count(),
            1,
            "the diagnostic must not be rendered inside itself:\n{}",
            rendered
        );
    }

    /// Folding must not let the upstream diagnostic overwrite what the reported one knows.
    #[test]
    fn folding_does_not_overwrite_reported_context() {
        let run_error =
            RunError::config_parse(Some("real.yaml".to_string()), "something went wrong");
        let upstream = Diagnostic::new("E_EMB_DIMS", "something went wrong")
            .with_context(serde_json::json!({ "path": "impostor.yaml" }));

        let folded = fold_upstream(diagnostic_for(&run_error, ReasonCode::ECfgParse), upstream);

        assert_eq!(folded.context["path"], "real.yaml");
    }

    /// The unloadable trace carries its code as an explicit reason rather than
    /// a new `RunErrorKind`, and both channels name the path and the loader
    /// detail in one sentence.
    #[test]
    fn unloadable_trace_names_path_and_detail_on_both_channels() {
        let error =
            PipelineError::trace_unloadable("traces/dup.jsonl", "duplicate prompt \"hello\"");
        let (run_error, reason) = match error {
            PipelineError::Classified {
                run_error, reason, ..
            } => (run_error, reason),
            PipelineError::Fatal(_) => panic!("trace_unloadable is classified"),
        };
        assert_eq!(reason, Some(ReasonCode::ETraceUnloadable));

        let diagnostic = diagnostic_for(&run_error, reason.expect("reason"));
        assert_eq!(diagnostic.code, "E_TRACE_UNLOADABLE");
        assert_eq!(diagnostic.source, "trace");
        let expected = "Trace traces/dup.jsonl: duplicate prompt \"hello\" is not loadable. \
            Correct the trace or point --trace-file at a corrected copy.";
        assert_eq!(diagnostic.fix_steps, vec![expected.to_string()]);

        // The same packing `into_exit_code` hands to `write_error_artifacts`.
        let context = next_step_context(&run_error, ReasonCode::ETraceUnloadable).expect("context");
        let outcome = RunOutcome::from_reason(
            ReasonCode::ETraceUnloadable,
            Some(run_error.message.clone()),
            Some(&context),
        );
        assert_eq!(outcome.reason_code, diagnostic.code);
        assert_eq!(outcome.next_step, Some(diagnostic.fix_steps[0].clone()));
        assert_eq!(outcome.exit_code, 2);
    }
}
