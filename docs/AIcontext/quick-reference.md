# Quick Reference

> **Purpose**: Fast lookup for AI agents - commands, patterns, exit codes, and common operations.
> **Support and version authority**: [Product Support](../reference/product-support.md) and [installation](../getting-started/installation.md).

## TL;DR - What is Assay?

**Assay** = an open evidence profile for privileged MCP tool actions, with a reference enforcing proxy.
- **Input**: Policy decisions, observations, evidence bundles and bounded external receipts
- **Output**: Offline-verifiable evidence and derived Trust Basis/Card, SARIF/JUnit/CI projections
- **Boundary**: An allow is not proof of a provider action; imported claims do not become verified outcomes. See [ADR-042](../architecture/ADR-042-evidence-first-positioning.md).

## Most Common Commands

```bash
# First-time setup
assay init --hello-trace      # In an empty directory, create a sample trace and config

# Validate the sample trace
assay validate --config eval.yaml --trace-file traces/hello.jsonl
assay run --config eval.yaml --trace-file traces/hello.jsonl

# CI gate (strict mode)
assay ci --strict --config eval.yaml --trace-file traces/hello.jsonl

# Trust compiler artifacts
assay evidence verify bundle.tar.gz
assay trust-basis generate bundle.tar.gz --out trust-basis.json
assay trust-card generate bundle.tar.gz --out-dir trustcard
# writes trustcard.json, trustcard.md, and static trustcard.html

# Debug failures
assay doctor                  # Diagnose common issues
assay explain --trace traces.jsonl --policy policy.yaml  # Explain violations
```

The `explain` example requires inputs accepted by that command's trace and policy
parser. It is not a drop-in recovery for every wrapper policy: the MCP quickstart
policy's `schemas` section is not accepted by `explain`. Do not remove constraints
to make a policy parse or infer that this reproduces the wrapper's decision.

## Evaluation Exit Codes

This is an evaluation-oriented summary, not a universal interpretation of every
command's process status. Read the command's typed result as well: `doctor` can
exit zero with unavailable capabilities; MCP request errors are not process exits.

| Code | Name | Reason Code Pattern | When |
|------|------|---------------------|------|
| 0 | SUCCESS | (none) | All tests pass |
| 1 | TEST_FAILURE | `E_TEST_FAILED`, `E_POLICY_VIOLATION`, `E_JUDGE_UNCERTAIN` | Test or policy failure; judge abstain → E_JUDGE_UNCERTAIN |
| 2 | CONFIG_ERROR | `E_CFG_PARSE`, `E_TRACE_NOT_FOUND`, `E_MISSING_CONFIG` | Config or input error |
| 3 | INFRA_ERROR | `E_JUDGE_UNAVAILABLE`, `E_RATE_LIMIT`, `E_TIMEOUT` | Infrastructure issue |
| 4 | Enforcement unavailable | See [exit codes](../reference/cli/index.md#exit-codes) | Requested sandbox network or monitor kernel enforcement could not be applied |

**Migration note**: Use `--exit-codes=v2` (default) or `--exit-codes=v1` for legacy behavior.

**DX Note**: `assay ci` treats Report IO failures (JUnit/SARIF writing) as **Warnings** (checks strictly pass), ensuring robust pipelines. Diagnostics are injected into `run.json` warnings.

## Reason Code Registry

### Config Errors (exit 2)
| Code | Meaning | Next Step |
|------|---------|-----------|
| `E_CFG_PARSE` | YAML/JSON parse error | argv `["assay","doctor","--config=<file>","--format","json"]` |
| `E_TRACE_NOT_FOUND` | Trace file missing | Check path exists |
| `E_MISSING_CONFIG` | Config file missing | `assay init` |
| `E_BASELINE_INVALID` | Baseline file invalid | `assay baseline record` |
| `E_POLICY_PARSE` | Policy YAML syntax error | argv `["assay","policy","validate","--input=<file>","--format","json"]` |

Parse a `Run argv:` JSON array and pass its elements directly to a process API. Never join
caller-controlled path elements into a shell command.

### Infra Errors (exit 3)
| Code | Meaning | Next Step |
|------|---------|-----------|
| `E_JUDGE_UNAVAILABLE` | LLM judge down | Check API key, retry |
| `E_RATE_LIMIT` | Rate limited | Wait, reduce concurrency |
| `E_PROVIDER_5XX` | Provider error | Retry, check status page |
| `E_TIMEOUT` | Request timeout | Increase timeout, check network |

### Test Failures (exit 1)
| Code | Meaning | Next Step |
|------|---------|-----------|
| `E_TEST_FAILED` | Test assertion failed | Inspect the test result; for a trace decision use `assay explain --trace traces.jsonl --policy policy.yaml` |
| `E_JUDGE_UNCERTAIN` | Judge returned abstain (could not decide) | Review the judge result and uncertainty; `explain` evaluates trace/policy decisions, not a positional test ID |
| `E_POLICY_VIOLATION` | Policy rule violated | Review policy or fix agent |
| `E_SEQUENCE_VIOLATION` | Wrong tool call order | Check sequence rules |

## Run / CI Output (PR gate, PR #159)

After `assay run` or `assay ci`:

| Output | Contents |
|--------|----------|
| **run.json** | `exit_code`, `reason_code`, `reason_code_version`, `seed_version`, `order_seed`, `judge_seed` (string or null), `judge_metrics` (abstain_rate, flip_rate, etc.) |
| **summary.json** | Same plus `seeds` object, `schema_version`, full `Summary` |
| **Console footer** | One line: `Seeds: seed_version=1 order_seed=… judge_seed=…`; then judge metrics line if present |

Seeds are **decimal strings or null** (no JSON number) for JS/TS precision safety. See [Run Output](run-output.md) and SPEC-PR-Gate-Outputs-v1.

## File Locations

| File | Purpose | Created By |
|------|---------|------------|
| `eval.yaml` | Main config | `assay init` |
| `policy.yaml` | Policy rules | `assay init` |
| `traces/*.jsonl` | Agent traces | SDK or import |
| `baseline.json` | Regression baseline | `assay run --export-baseline` |
| `run.json` | Run outcome (exit, reason_code, seeds, judge_metrics, sarif.omitted when truncated) | `assay run` / `assay ci` |
| `summary.json` | Machine-readable summary (seeds, judge_metrics, sarif.omitted when truncated) | `assay run` / `assay ci` |
| `.github/workflows/assay.yml` | CI workflow | `assay init --ci` |
| `.assay/reports/junit.xml` | JUnit output | `assay run --junit` |
| `.assay/reports/sarif.json` | SARIF output (truncated at 25k results by default; run.json/summary have sarif.omitted when truncated) | `assay run --sarif` |
| `.assay/evidence/*.tar.gz` | Evidence bundles | Test runs |

## GitHub Action Usage

```yaml
# Recommended (v3 action)
- uses: Rul1an/assay-action@v3
  with:
    fail_on: error      # error | warn | info | none
    sarif: true         # Upload to Security tab
    comment_diff: true  # PR comment on findings

# Alternative (CLI only)
- run: |
    assay ci \
      --config ci-eval.yaml \
      --trace-file traces/ci.jsonl \
      --junit .assay-reports/junit.xml \
      --sarif .assay-reports/sarif.json
```

## Policy Quick Reference

```yaml
# One policy file for assay mcp wrap, assay_check_args and assay_check_sequence
version: "2.0"
name: "agent-policy"

schemas:            # assay mcp wrap and assay_check_args: one JSON Schema per tool
  filesystem_read:
    type: object
    properties:
      path:
        type: string
        pattern: "^/allowed/.*"
    required: [path]

  http_request:
    type: object
    properties:
      url:
        type: string
        not: { pattern: "\\.internal\\." }
    required: [url]

sequences:          # assay_check_sequence
  - type: before
    first: authenticate
    then: fetch_data
```

```yaml
# Name-only compatibility dialect for assay_policy_decide
# Exact string membership; wildcard-looking names stay literal.
# Any root key other than blocklist, version and name is E_POLICY_PARSE.
blocklist:
  - "rm_rf"
  - "drop_database"
```

## Trace Format

Use the [complete episode example](../concepts/traces.md#trace-format) for
CLI replay. The compact tool dictionaries below are inputs to SDK methods.

## Python SDK Quick Start

For the example, save this policy as `policy.yaml`:

```yaml
version: "1"
name: coverage-example
tools:
  allow: [read_file]
```

```python
from assay import AssayClient, Coverage, validate

# Record traces
client = AssayClient("traces.jsonl")
client.record_trace({"tool": "read_file", "args": {"path": "/tmp/x"}})

# Validate
traces = [[{"tool": "read_file", "args": {"path": "/tmp/x"}}]]
result = validate("policy.yaml", traces)
assert result["meets_threshold"]

# Coverage analysis
coverage = Coverage("policy.yaml")
report = coverage.analyze(traces, min_coverage=80.0)
print(f"Coverage: {report['overall_coverage_pct']}%")
```

## MCP Server Quick Start

`assay mcp wrap` requires a server command after `--`. Follow the
[Filesystem recipe](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
for a working command, policy and decision log. Keep enforcement enabled
when testing a denied write. A dry run can forward the call.

## Evidence Commands

```bash
# Export bundle from profile
assay evidence export --profile profile.yaml --out bundle.tar.gz

# Verify bundle integrity
assay evidence verify bundle.tar.gz

# Lint for security issues (SARIF output)
assay evidence lint bundle.tar.gz --format sarif

# Compare two bundles
assay evidence diff baseline.tar.gz current.tar.gz
```

## Tool Signing

```bash
# Generate keypair
assay mcp tool keygen --out keys/

# Sign tool definition
assay mcp tool sign tool.json --key keys/private.pem --out tool-signed.json

# Verify signature (tool definitions are JSON; exit 0 only when a signature verified,
# or the trust policy does not require one)
assay mcp tool verify tool-signed.json --trust-policy trust.yaml
```

## Common Patterns

### Pattern 1: CI Gate
```bash
assay run --config eval.yaml --trace-file traces.jsonl --baseline baseline.json
# Exit 0 = merge allowed
# Exit 1 = block PR
```

### Pattern 2: Learning Mode
```bash
assay policy record --output policy.yaml -- your-agent-command
assay policy generate -i traces/session.jsonl --output policy.yaml
```

### Pattern 3: Debug Violation
```bash
assay doctor                           # Check setup
assay explain --trace traces.jsonl --policy policy.yaml  # Explain failure
assay coverage --trace-file traces.jsonl # Check coverage
```

### Pattern 4: Baseline Regression
```bash
# On main branch
assay run --config eval.yaml --export-baseline baseline.json

# On feature branch
assay run --config eval.yaml --baseline baseline.json
```

## Crate Responsibilities

| Crate | Responsibility | Key Types |
|-------|----------------|-----------|
| `assay-core` | Evaluation engine | `Runner`, `Store`, `EvalConfig` |
| `assay-cli` | CLI interface | `Cli`, `Command`, dispatchers |
| `assay-metrics` | Metric implementations | `MustContain`, `JsonSchema`, etc. |
| `assay-mcp-server` | MCP proxy | `McpProxy`, JSON-RPC handlers |
| `assay-policy` | Policy compilation | `CompiledPolicy`, Tier 1/2 |
| `assay-evidence` | Evidence bundles | `BundleWriter`, `Manifest` |
| `assay-monitor` | eBPF monitoring | Linux kernel integration |

## Key Paths in Codebase

```
crates/assay-cli/src/cli/commands/mod.rs  # Command dispatch
crates/assay-core/src/engine/runner.rs    # Test execution
crates/assay-core/src/storage/store.rs    # SQLite persistence
crates/assay-core/src/mcp/proxy.rs        # MCP proxy
crates/assay-core/src/report/sarif.rs     # SARIF output
crates/assay-cli/src/templates.rs         # CI templates
infra/bpf-runner/health_check.sh          # Runner health
.github/workflows/kernel-matrix.yml       # eBPF CI
```

## Environment Variables

| Variable | Purpose | Default |
|----------|---------|---------|
| `RUST_LOG` | Log level | `info` |
| `ASSAY_EXIT_CODES` | Exit code version | `v2` |
| `OPENAI_API_KEY` | LLM API key | (required for judge) |

## Related Documentation

- [Run Output](run-output.md) - run.json / summary.json contract (seeds, judge_metrics)
- [Decision Trees](decision-trees.md) - When to use which approach
- [Entry Points](entry-points.md) - Full command reference
- [Codebase Overview](codebase-overview.md) - Architecture details
