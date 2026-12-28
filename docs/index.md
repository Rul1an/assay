---
title: Open-source MCP policy enforcement and verifiable evidence
description: Check local MCP tool calls in Claude Code, Codex and Cursor. Try a blocked write, detect tool changes and verify recorded decisions offline.
---

<h1 align="center">
  <br>
  <img src="assets/logo.svg" alt="Assay Logo" width="200">
  <br>
  Assay
  <br>
</h1>

<p class="subtitle">Check MCP tool calls against a policy and review the decisions offline.</p>

[Try MCP policy enforcement](guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
on a local Filesystem server. List a folder, see a write blocked and inspect
the decision log. You can run the demo without an AI account.

[Block MCP tool calls](guides/block-mcp-tool-calls.md) · [Detect tool definition changes](guides/detect-mcp-tool-drift.md) · [Verify MCP decisions offline](guides/verify-mcp-decisions-offline.md)

Assay compiles **agent runtime signals** and selected external outcomes into
**verifiable evidence** and bounded **Trust Basis claims**. MCP policy
enforcement is the fast path: Assay can sit between an agent and its tools, make
deterministic allow/deny decisions, and preserve the evidence chain for CI,
security review, and audit without a hosted backend.

If you already have machine-readable AI run artifacts, start with the smallest
receipt path: [Promptfoo JSONL to evidence receipts](use-cases/evidence-receipts-from-promptfoo-jsonl.md).
For runtime flag decisions, use the second adoption path:
[OpenFeature EvaluationDetails to CI Review Artifact](use-cases/openfeature-evaluationdetails-to-ci-review-artifact.md).
For model inventory/provenance boundaries, use the third adoption path:
[CycloneDX ML-BOM Model to Inventory Receipt](use-cases/cyclonedx-mlbom-model-to-inventory-receipt.md).

---

## Install

```bash
curl -fsSL https://getassay.dev/install.sh | sh
```

Install pin: [`v9.3.0`](https://github.com/Rul1an/assay/releases/tag/v9.3.0). Continue with the [release-pinned agent golden path](guides/agent-golden-path.md), which records the driven CLI/MCP outcomes and their explicit non-claims.

## Core Capabilities

<div class="grid cards" markdown>

-   :material-shield-check:{ .lg .middle } __Protocol Policy Enforcement__

    ---

    Validate MCP tool calls against JSON Schema constraints, sequence rules, and allowlists. No LLM calls in CI.

    [:octicons-arrow-right-24: Policy Reference](reference/config/policies.md)

-   :material-package-variant-closed:{ .lg .middle } __Evidence Bundles__

    ---

    Tamper-evident audit trails with content-addressed IDs. Verify bundles offline and keep canonical evidence separate from projections.

    [:octicons-arrow-right-24: Evidence Guide](concepts/traces.md)

-   :material-clipboard-check:{ .lg .middle } __Trust Basis & Receipts__

    ---

    Compile verified bundles into Trust Basis claims and import bounded external receipt families for eval outcomes, runtime decisions, and model inventory.

    [:octicons-arrow-right-24: Receipt Matrix](reference/receipt-family-matrix.json)
    [:octicons-arrow-right-24: Promptfoo JSONL Receipts](use-cases/evidence-receipts-from-promptfoo-jsonl.md)
    [:octicons-arrow-right-24: OpenFeature Decision Receipts](use-cases/openfeature-evaluationdetails-to-ci-review-artifact.md)
    [:octicons-arrow-right-24: CycloneDX Inventory Receipts](use-cases/cyclonedx-mlbom-model-to-inventory-receipt.md)

-   :material-key:{ .lg .middle } __Tool Signing__

    ---

    Ed25519 signatures for tool definitions. DSSE envelope format. Trust policies for supply chain security.

    [:octicons-arrow-right-24: Signing Spec](architecture/SPEC-Tool-Signing-v1.md)

</div>

## Quick Start

### 1. Capture Traces

```bash
assay import --format inspector session.json --out-trace trace.jsonl
```

### 2. Validate

```bash
assay validate --trace-file trace.jsonl --format sarif
```

### 3. Export Evidence

```bash
assay profile init --output assay-profile.yaml --name quickstart
assay evidence export --profile assay-profile.yaml --out bundle.tar.gz
assay evidence verify bundle.tar.gz
```

### 4. Generate Trust Artifacts

```bash
assay trust-basis generate bundle.tar.gz --out trust-basis.json
assay trust-card generate bundle.tar.gz --out-dir trustcard
```

`trustcard.json` is the canonical Trust Card artifact. `trustcard.md` and
`trustcard.html` are deterministic reviewer projections of the same claim rows
and frozen non-goals.

### 5. Optional: Lint with a Pack

```bash
assay evidence lint --pack eu-ai-act-baseline bundle.tar.gz
```

| Result | Exit Code | Output |
|--------|-----------|--------|
| Pass | `0` | Summary |
| Fail | `1` | SARIF with findings |
| Error | `2` | Config/Schema validation |

## GitHub Action

```yaml
- uses: Rul1an/assay-action@v3
```

Zero-config. Discovers evidence bundles, verifies integrity, uploads SARIF to GitHub Security.

[:octicons-arrow-right-24: GitHub Action Guide](guides/github-action.md)

## Defense in Depth: Runtime Enforcement (Linux, Optional)

Optional kernel-level hardening for Linux deployments.

```bash
# Landlock sandbox (rootless); its policy is a separate format from policy.yaml
assay sandbox --policy sandbox-policy.yaml -- python agent.py

# eBPF/LSM kernel-level enforcement
sudo assay monitor --policy policy.yaml --pid <agent-pid>
```

## Standards Alignment

| Standard | Integration |
|----------|-------------|
| CloudEvents v1.0 | Evidence envelope format |
| W3C Trace Context | `traceparent` correlation |
| SARIF 2.1.0 | GitHub Code Scanning |
| EU AI Act Article 12 | Optional pack mapping |

## Next Steps

- [**Getting Started**](getting-started/index.md)
- [**Scope & Boundaries**](concepts/scope.md)
- [**Evidence Receipts Technical Note**](notes/EVIDENCE-RECEIPTS-FOR-AI-OUTCOMES-RUNTIME-DECISIONS-MODEL-INVENTORY.md)
- [**Promptfoo JSONL to Evidence Receipts**](use-cases/evidence-receipts-from-promptfoo-jsonl.md)
- [**OpenFeature EvaluationDetails to CI Review Artifact**](use-cases/openfeature-evaluationdetails-to-ci-review-artifact.md)
- [**CycloneDX ML-BOM Model to Inventory Receipt**](use-cases/cyclonedx-mlbom-model-to-inventory-receipt.md)
- [**Evidence Receipt Assurance Mapping**](notes/EVIDENCE-RECEIPT-ASSURANCE-MAPPING.md)
- [**Receipt Family Matrix**](reference/receipt-family-matrix.json)
- [**Receipt Schema Registry**](reference/receipt-schemas/README.md)
- [**Operator Proof Flow**](guides/operator-proof-flow.md)
- [**Python SDK**](getting-started/python-quickstart.md)
- [**OpenTelemetry & Langfuse**](guides/otel-langfuse.md)
- [**CLI Reference**](reference/cli/index.md)
- [**Architecture**](architecture/index.md)
