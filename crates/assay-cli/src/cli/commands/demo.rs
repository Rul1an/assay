use crate::cli::args::DemoArgs;
use anyhow::Context;
use assay_core::validate::{validate_with_trace_metrics, TraceMetrics, ValidateOptions};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

fn missing(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}

fn demo_word(path: &Path) -> Option<std::borrow::Cow<'_, str>> {
    let name = path.to_str()?;
    if name.chars().any(char::is_control) {
        return None;
    }
    super::command_line::shell_word(name)
}

pub async fn cmd_demo(args: DemoArgs) -> anyhow::Result<i32> {
    let demo_dir = args.out;
    fs::create_dir_all(&demo_dir)?;

    // 1. Create Config File (The Rules and The Test Runner)
    // Each test carries its tool-argument schemas inline, the form `assay run` reads without a
    // policy file and without resolving a path, so the printed `assay validate` works from any
    // directory. A tool's entry is a JSON Schema for its arguments.
    let config_path = demo_dir.join("assay.yaml");
    let trace_path = demo_dir.join("traces.jsonl");
    // Check both names before writing either. create_new remains authoritative if a name races.
    for path in [&config_path, &trace_path] {
        if !missing(path) {
            let hint = (2..=10)
                .map(|i| format!("assay-demo-{i}"))
                .find(|name| missing(Path::new(name)))
                .map(|name| format!("Try: assay demo --out {name}"))
                .unwrap_or_else(|| "Choose a new directory with assay demo --out.".into());
            anyhow::bail!(
                "failed to write demo file {}: path already exists or is inaccessible. {hint}",
                path.display()
            );
        }
    }
    let config_content = r#"version: 1
suite: demo
model: gpt-4o-mini
tests:
  - id: demo_trace_1
    input: "find assay rules"
    expected:
      type: args_valid
      schema:
        version: "2.0"
        schemas:
          Search:
            type: object
            properties:
              query:
                type: string
                pattern: "^[a-zA-Z0-9 ]+$"
  - id: demo_trace_2
    input: "calculate 1 + 2"
    expected:
      type: args_valid
      schema:
        version: "2.0"
        schemas:
          Calculate:
            type: object
            properties:
              operation:
                type: string
                enum: ["add", "subtract"]
"#;

    // 2. Create Traces
    // Preserve the tool-call metadata that replay produced for both original demo rows.
    let trace_content = r#"{"type": "episode_start", "episode_id": "demo_trace_1", "timestamp": 0, "input": {"prompt": "find assay rules"}, "meta": {"tool_calls": [{"id": "legacy-v1", "tool_name": "Search", "args": {"query": "assay rules"}, "result": null, "error": null, "index": 0, "ts_ms": 0}]}}
{"type": "step", "episode_id": "demo_trace_1", "step_id": "demo_trace_1-step-0", "timestamp": 1, "kind": "llm_completion", "content": "detecting 123"}
{"type": "episode_end", "episode_id": "demo_trace_1", "timestamp": 2, "final_output": "detecting 123"}
{"type": "episode_start", "episode_id": "demo_trace_2", "timestamp": 0, "input": {"prompt": "calculate 1 + 2"}, "meta": {"tool_calls": [{"id": "legacy-v1", "tool_name": "Calculate", "args": {"operation": "add", "x": 1, "y": 2}, "result": null, "error": null, "index": 0, "ts_ms": 0}]}}
{"type": "step", "episode_id": "demo_trace_2", "step_id": "demo_trace_2-step-0", "timestamp": 1, "kind": "llm_completion", "content": "3"}
{"type": "episode_end", "episode_id": "demo_trace_2", "timestamp": 2, "final_output": "3"}
"#;
    for (path, content) in [(&config_path, config_content), (&trace_path, trace_content)] {
        fs::File::create_new(path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
            .with_context(|| format!("failed to write demo file {}", path.display()))?;
    }

    println!("✓ Created demo environment in {}", demo_dir.display());
    println!("  - Config: {}", config_path.display());
    println!("  - Traces: {}", trace_path.display());
    println!();
    println!("Running validation...");
    println!();

    // 3. Run Validation, deciding each test with the metric `assay run` uses, as
    // `assay validate` does.
    let cfg = assay_core::config::load_config(&config_path, false, true)?;

    let opts = ValidateOptions {
        trace_file: Some(trace_path.clone()),
        baseline_file: None,
        replay_strict: false,
    };
    let metrics = TraceMetrics {
        sequence_valid: &assay_metrics::sequence_valid::SequenceValidMetric,
        args_valid: &assay_metrics::args_valid::ArgsValidMetric,
    };

    let report = validate_with_trace_metrics(&cfg, &opts, &metrics).await?;

    // Print success
    if report.diagnostics.is_empty() {
        println!("✅ Validation Passed!");
        println!("  Rules checked:");
        println!("    - Search.query");
        println!("    - Calculate.operation");
        println!();
        println!("Next steps:");
        println!("  1. Edit the rules in assay.yaml inside the demo directory.");
        if let (Some(config), Some(trace)) = (demo_word(&config_path), demo_word(&trace_path)) {
            println!("  2. Run validation:  assay validate --config {config} --trace-file {trace}");
        } else {
            println!("  2. From inside the demo directory, run:");
            println!("     assay validate --config assay.yaml --trace-file traces.jsonl");
        }
        Ok(0)
    } else {
        // Should not happen in demo, but just in case
        for d in report.diagnostics {
            println!("{}", d.format_terminal());
        }
        Ok(1)
    }
}
