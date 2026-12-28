use super::super::args::{CiArgs, JudgeArgs, RunArgs};
use super::pipeline_error::{elapsed_ms, PipelineError};
use super::run_output::decide_run_outcome;
use super::runner_builder::{build_runner, ensure_parent_dir};
use crate::exit_codes::{
    reason_for_unloadable_explicit_config, ExitCodeVersion, ReasonCode, RunOutcome,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone)]
pub(crate) struct PipelineInput {
    pub config: PathBuf,
    pub db: PathBuf,
    pub trace_file: Option<PathBuf>,
    pub baseline: Option<PathBuf>,
    pub export_baseline: Option<PathBuf>,
    pub strict: bool,
    pub rerun_failures: u32,
    pub quarantine_mode: String,
    pub embedder: String,
    pub embedding_model: String,
    pub refresh_embeddings: bool,
    pub incremental: bool,
    pub refresh_cache: bool,
    pub no_cache: bool,
    pub judge: JudgeArgs,
    pub replay_strict: bool,
    pub deny_deprecations: bool,
    pub allow_ineffective_assertions: bool,
    pub redact_prompts: bool,
    pub exit_codes: ExitCodeVersion,
    pub ingest_trace_on_replay_strict: bool,
    pub strict_zero_reruns: bool,
    pub latest_stored_episode: bool,
    /// Global `--quiet`: suppress the progress banner and progress-sink
    /// lines only. Warnings, reason codes, fatal diagnostics, and machine
    /// output are unaffected.
    pub quiet: bool,
    /// Set only by replay: the config came from a bundle, and its file references must name these
    /// verified members (see `assay_core::config::load_replay_config_with_cause`).
    pub replay_members: Option<ReplayMembers>,
}

/// The verified members of a replay bundle and the workspace they were materialized in.
#[derive(Clone)]
pub(crate) struct ReplayMembers {
    pub seed_override: Option<u64>,
    pub workspace: PathBuf,
    pub members: BTreeSet<String>,
}

impl PipelineInput {
    pub(crate) fn from_run(args: &RunArgs, quiet: bool) -> Self {
        Self {
            config: args.config.clone(),
            db: args.db.clone(),
            trace_file: args.trace_file.clone(),
            baseline: args.baseline.clone(),
            export_baseline: args.export_baseline.clone(),
            strict: args.strict,
            rerun_failures: args.rerun_failures,
            quarantine_mode: args.quarantine_mode.clone(),
            embedder: args.embedder.clone(),
            embedding_model: args.embedding_model.clone(),
            refresh_embeddings: args.refresh_embeddings,
            incremental: args.incremental,
            refresh_cache: args.refresh_cache,
            no_cache: args.no_cache,
            judge: args.judge.clone(),
            replay_strict: args.replay_strict,
            deny_deprecations: args.deny_deprecations,
            allow_ineffective_assertions: args.allow_ineffective_assertions,
            redact_prompts: args.redact_prompts,
            exit_codes: args.exit_codes,
            ingest_trace_on_replay_strict: false,
            strict_zero_reruns: false,
            latest_stored_episode: args.latest_stored_episode,
            quiet,
            replay_members: None,
        }
    }

    pub(crate) fn from_ci(args: &CiArgs, quiet: bool) -> Self {
        Self {
            config: args.config.clone(),
            db: args.db.clone(),
            trace_file: args.trace_file.clone(),
            baseline: args.baseline.clone(),
            export_baseline: args.export_baseline.clone(),
            strict: args.strict,
            rerun_failures: args.rerun_failures,
            quarantine_mode: args.quarantine_mode.clone(),
            embedder: args.embedder.clone(),
            embedding_model: args.embedding_model.clone(),
            refresh_embeddings: args.refresh_embeddings,
            incremental: args.incremental,
            refresh_cache: args.refresh_cache,
            no_cache: args.no_cache,
            judge: args.judge.clone(),
            replay_strict: args.replay_strict,
            deny_deprecations: args.deny_deprecations,
            allow_ineffective_assertions: args.allow_ineffective_assertions,
            redact_prompts: args.redact_prompts,
            exit_codes: args.exit_codes,
            ingest_trace_on_replay_strict: true,
            strict_zero_reruns: true,
            latest_stored_episode: args.latest_stored_episode,
            quiet,
            replay_members: None,
        }
    }
}

pub(crate) struct PipelineSuccess {
    pub cfg: assay_core::model::EvalConfig,
    pub artifacts: assay_core::report::RunArtifacts,
    pub outcome: RunOutcome,
    pub timings: PipelineTimings,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PipelineTimings {
    pub total_ms: u64,
    pub config_load_ms: Option<u64>,
    pub ingest_ms: Option<u64>,
    pub runner_build_ms: Option<u64>,
    pub run_suite_ms: Option<u64>,
}

pub(crate) async fn execute_pipeline(
    input: &PipelineInput,
    legacy_mode: bool,
) -> Result<PipelineSuccess, PipelineError> {
    let pipeline_start = Instant::now();
    let mut timings = PipelineTimings::default();

    if let Err(e) = ensure_parent_dir(&input.db) {
        return Err(PipelineError::cfg_parse(
            input.db.display().to_string(),
            format!("Failed to create DB dir: {}", e),
        ));
    }

    if input.baseline.is_some() && input.export_baseline.is_some() {
        return Err(PipelineError::invalid_args(
            "Cannot use --baseline and --export-baseline together",
        ));
    }

    let mut cfg = {
        let config_start = Instant::now();
        let opts = assay_core::config::LoadOptions {
            legacy_mode,
            strict_unknown_fields: input.deny_deprecations,
            allow_ineffective_assertions: input.allow_ineffective_assertions,
        };
        let loaded = match &input.replay_members {
            Some(replay) => assay_core::config::load_replay_config_with_cause(
                &input.config,
                opts,
                &replay.workspace,
                &replay.members,
            ),
            None => assay_core::config::load_config_with_cause(&input.config, opts),
        };
        match loaded {
            Ok(c) => {
                timings.config_load_ms = Some(elapsed_ms(config_start));
                c
            }
            Err(e) => {
                let path = input.config.display().to_string();
                let msg = e.to_string();
                return Err(match reason_for_unloadable_explicit_config(&e) {
                    ReasonCode::EMissingConfig => PipelineError::missing_cfg(path, msg),
                    // Unloadable, or any future arm the classifier should not
                    // invent as a more specific absence.
                    _ => PipelineError::cfg_parse(path, msg),
                });
            }
        }
    };

    if let Some(seed) = input.replay_members.as_ref().and_then(|r| r.seed_override) {
        cfg.settings.seed = Some(seed);
    }

    if !cfg.is_legacy() && cfg.has_legacy_usage() {
        let msg = format!(
            "Deprecated policy file usage detected in version {} config. Run 'assay migrate' to inline policies.",
            cfg.version
        );
        if input.deny_deprecations {
            return Err(PipelineError::cfg_parse(
                input.config.display().to_string(),
                msg,
            ));
        }
        eprintln!("WARN: {}", msg);
    }

    if cfg.model == "trace" && input.trace_file.is_none() {
        let starter = input.replay_members.is_none()
            && input.config == std::path::Path::new("eval.yaml")
            && cfg.suite == "hello_smoke"
            && std::path::Path::new("traces/hello.jsonl").is_file();
        return Err(PipelineError::missing_trace_argument(starter));
    }

    let store = match assay_core::storage::Store::open(&input.db) {
        Ok(s) => s,
        Err(e) => {
            return Err(PipelineError::cfg_parse(
                input.db.display().to_string(),
                format!("Failed to open DB: {}", e),
            ));
        }
    };

    if let Err(e) = store.init_schema() {
        return Err(PipelineError::cfg_parse(
            input.db.display().to_string(),
            format!("Failed to init DB schema: {}", e),
        ));
    }
    let reruns = if input.strict_zero_reruns && input.strict {
        0
    } else {
        input.rerun_failures
    };

    let runner_build_start = Instant::now();
    let runner = build_runner(
        store,
        &input.trace_file,
        &cfg,
        reruns,
        &input.quarantine_mode,
        &input.embedder,
        &input.embedding_model,
        input.refresh_embeddings,
        input.incremental,
        input.refresh_cache || input.no_cache,
        &input.judge,
        &input.baseline,
        input.config.clone(),
        input.replay_strict,
    )
    .await;
    timings.runner_build_ms = Some(elapsed_ms(runner_build_start));

    let runner = match runner {
        Ok(r) => r,
        Err(e) => {
            // Typed loader errors classify by type, not by the
            // "failed to load trace" context text they carry. A missing file
            // stays `E_TRACE_NOT_FOUND` with its real path; a file whose
            // contents are not a loadable replay trace is `E_TRACE_UNLOADABLE`.
            if let Some(loader) = e.chain().find_map(|cause| {
                cause.downcast_ref::<assay_core::providers::trace::TraceLoadError>()
            }) {
                let path = input
                    .trace_file
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .or_else(|| loader.path().map(str::to_string))
                    .unwrap_or_else(|| "<trace.jsonl>".to_string());
                if loader.is_not_found() {
                    return Err(PipelineError::from_run_error(
                        assay_core::errors::RunError::trace_not_found(path, loader.detail()),
                    ));
                }
                return Err(PipelineError::trace_unloadable(path, loader.detail()));
            }
            if let Some(diag) = assay_core::errors::try_map_error(&e) {
                return Err(PipelineError::from_diagnostic(
                    input.config.display().to_string(),
                    &diag,
                ));
            }
            return Err(PipelineError::from_run_error(
                assay_core::errors::RunError::from_anyhow(&e),
            ));
        }
    };

    if let Err(e) = runner.store.clear_assertion_eval_scope() {
        return Err(PipelineError::cfg_parse(
            input.db.display().to_string(),
            format!("Failed to reset assertion eval scope: {}", e),
        ));
    }
    if let Err(e) = runner
        .store
        .set_latest_stored_episode_eval(input.latest_stored_episode)
    {
        return Err(PipelineError::cfg_parse(
            input.db.display().to_string(),
            format!("Failed to set latest-stored-episode eval: {}", e),
        ));
    }

    let needs_episode_ingest = cfg.tests.iter().any(|tc| {
        tc.assertions
            .as_deref()
            .is_some_and(assay_core::agent_assertions::assertions_require_stored_episode)
    });
    let should_ingest =
        (input.ingest_trace_on_replay_strict && input.replay_strict) || needs_episode_ingest;

    if should_ingest {
        if let Some(trace_path) = &input.trace_file {
            let ingest_start = Instant::now();
            match assay_core::trace::ingest::ingest_into_store(&runner.store, trace_path) {
                Ok(stats) => {
                    timings.ingest_ms = Some(elapsed_ms(ingest_start));
                    eprintln!(
                        "auto-ingest: loaded {} events into {} (from {})",
                        stats.event_count,
                        input.db.display(),
                        trace_path.display()
                    );
                }
                Err(e) => {
                    let msg = format!("Failed to ingest trace: {}", e);
                    return Err(if trace_path.exists() {
                        PipelineError::cfg_parse(trace_path.display().to_string(), msg)
                    } else {
                        PipelineError::from_run_error(
                            assay_core::errors::RunError::trace_not_found(
                                trace_path.display().to_string(),
                                "trace path does not exist",
                            ),
                        )
                    });
                }
            }
        }
    }

    let total = cfg.tests.len();
    // Global `--quiet` governs exactly these two progress sites. Every other
    // stderr line in this pipeline (WARN lines, diagnostics, summaries) is
    // unaffected by construction: none of them consults `input.quiet`.
    if total > 0 && !input.quiet {
        eprintln!("Running {} tests...", total);
    }
    let progress = if input.quiet {
        None
    } else {
        assay_core::report::console::default_progress_sink(total)
    };
    let run_suite_start = Instant::now();
    let mut artifacts = runner.run_suite(&cfg, progress).await.map_err(|error| {
        error
            .downcast_ref::<assay_core::errors::RunError>()
            .cloned()
            .map(PipelineError::from_run_error)
            .unwrap_or(PipelineError::Fatal(error))
    })?;
    timings.run_suite_ms = Some(elapsed_ms(run_suite_start));

    if input.redact_prompts {
        let policy = assay_core::redaction::RedactionPolicy::new(true);
        for row in &mut artifacts.results {
            policy.redact_judge_metadata(&mut row.details);
        }
    }

    let outcome = decide_run_outcome(&artifacts.results, input.strict, input.exit_codes);
    timings.total_ms = elapsed_ms(pipeline_start);

    Ok(PipelineSuccess {
        cfg,
        artifacts,
        outcome,
        timings,
    })
}
