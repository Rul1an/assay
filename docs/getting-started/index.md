# Getting Started

Install Assay and choose a first test with explicit inputs.

For the reproducible release contract, use the [release-pinned agent golden path](../guides/agent-golden-path.md). This page is the shorter human introduction.

## Overview

This guide covers:

1. [**Installation**](installation.md) — Install the Assay CLI
2. [**Quick Start**](quickstart.md) — Validate a built-in sample, then try a real MCP server
3. [**Your First Test**](first-test.md) — Write a custom policy from scratch
4. [**CI Integration**](ci-integration.md) — Add Assay to GitHub Actions / GitLab CI
5. [**Operator Proof Flow**](../guides/operator-proof-flow.md) — See trace ingest, shipped control-evidence linting, and proof-kit verification as one flow

---

## Prerequisites

- For the [sample trace](quickstart.md), install the CLI and use an empty writable directory.
- For a Cargo build, check the [Rust requirements](../reference/rust-support.md).
- Python is needed for the [Python SDK](python-quickstart.md) and the model-free Filesystem replay. The latter also needs Node.js 24 and npm.
- For the import below, supply an Inspector session saved as `session.json` and an `eval.yaml` configured for that trace.

## Import an Existing Session

```bash
# Install
cargo install assay-cli --version 9.4.0 --locked

# Import your existing MCP session as a trace
mkdir -p traces
assay import --format inspector session.json --out-trace traces/session.jsonl

# Run tests
assay run --config eval.yaml --trace-file traces/session.jsonl

# Add to CI
# Copy the GitHub Action from ci-integration.md
```

This runs the recorded evaluation path. A clean result still depends on the supplied config and trace being complete.

---

## What You'll Learn

By the end of this guide, you'll understand:

| Concept | What it does |
|---------|--------------|
| **Traces** | Recorded agent behavior (the "golden" reference) |
| **Policies** | Rules that define correct behavior |
| **Metrics** | Functions that validate output |
| **Replay** | Reuses recorded outputs; repeatability depends on fixed inputs and deterministic evaluators. Live evaluators can still make API calls. |

---

## Next Steps

<div class="grid cards" markdown>

-   :material-download:{ .lg .middle } __Installation__

    ---

    Choose a CLI installation route and follow its verification instructions.

    [:octicons-arrow-right-24: Install now](installation.md)

-   :material-rocket-launch:{ .lg .middle } __Quick Start__

    ---

    Run a local mock test or import an existing trace.

    [:octicons-arrow-right-24: Quick start](quickstart.md)

-   :material-shield-search:{ .lg .middle } __Operator Proof Flow__

    ---

    See one compact operator story: import, shipped pack evaluation, and offline release verification.

    [:octicons-arrow-right-24: Operator proof flow](../guides/operator-proof-flow.md)

</div>
