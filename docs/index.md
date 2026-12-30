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

Assay checks calls routed through its MCP wrapper. An allow means the policy
permitted a call. It does not show what the server did, or cover tools your
editor runs outside the wrapper. You can package the recorded decisions for
[offline review](guides/verify-mcp-decisions-offline.md).

If you already have machine-readable AI run artifacts, start with the smallest
receipt path: [Promptfoo JSONL to evidence receipts](use-cases/evidence-receipts-from-promptfoo-jsonl.md).
For runtime flag decisions, use the second adoption path:
[OpenFeature EvaluationDetails to CI Review Artifact](use-cases/openfeature-evaluationdetails-to-ci-review-artifact.md).
For model inventory/provenance boundaries, use the third adoption path:
[CycloneDX ML-BOM Model to Inventory Receipt](use-cases/cyclonedx-mlbom-model-to-inventory-receipt.md).

---

## Install

On macOS or Linux, run the installer and check that `assay` is on your PATH.
For Windows, Homebrew or Cargo, see [installation](getting-started/installation.md).

```bash
curl -fsSL https://getassay.dev/install.sh | sh
assay --version
```

Install pin: [`v9.4.0`](https://github.com/Rul1an/assay/releases/tag/v9.4.0). Continue with the [release-pinned agent golden path](guides/agent-golden-path.md), which records the driven CLI/MCP outcomes and their explicit non-claims.

## Core Capabilities

<div class="grid cards" markdown>

-   :material-shield-check:{ .lg .middle } __Protocol Policy Enforcement__

    ---

    Validate MCP tool calls against JSON Schema constraints, sequence rules, and allowlists. Policy checks run locally.

    [:octicons-arrow-right-24: Policy Reference](reference/config/policies.md)

-   :material-package-variant-closed:{ .lg .middle } __Evidence Bundles__

    ---

    Verify retained events offline and see which metadata the bundle ID covers.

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

### Check a sample trace

Start in an empty, writable directory. No repository checkout, model key
or saved session is required.

```bash
assay init --hello-trace
assay validate --config eval.yaml --trace-file traces/hello.jsonl
```

Look for `Validation OK`. This validates a local fixture. To see enforcement
on a live server, follow the [Filesystem demo](guides/block-mcp-tool-calls.md).
If you already have an Inspector export and a matching evaluation config, use
[Import from MCP Inspector](getting-started/quickstart.md#import-from-mcp-inspector).

### Verify a sample bundle

This separate example starts with an empty profile. It does **not** export
the trace above or show that an agent ran.

```bash
assay profile init --output assay-profile.yaml --name quickstart
assay evidence export --profile assay-profile.yaml --out bundle.tar.gz
assay evidence verify bundle.tar.gz
```

Expect `Bundle verified (bundle.tar.gz): OK`. To inspect the verified bundle,
see [Trust Basis](reference/cli/trust-basis.md) and [Trust Card](reference/cli/trust-card.md).
For a pack check with machine-readable findings, request SARIF explicitly:

```bash
assay evidence lint --pack eu-ai-act-baseline --format sarif bundle.tar.gz > results.sarif
```

The pack checks specific evidence rules. Passing them does not establish legal compliance.

## GitHub Action

After checkout, place a bundle under `.assay/evidence/` or `evidence/`.
Use this step when a missing bundle should fail the job:

```yaml
- uses: Rul1an/assay-action@v3
  with:
    evidence_mode: required
```

By default, discovery is optional. For SARIF permissions and setup, see the
[GitHub Action guide](guides/github-action.md).

## Defense in Depth: Runtime Enforcement (Linux, Optional)

Check the [sandbox requirements](reference/cli/sandbox.md) before running a
command under Landlock. The [runtime monitor](guides/runtime-monitor.md)
uses a separate policy and needs a compatible Linux kernel. Inspect enforcement
health before claiming a rule was applied.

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
