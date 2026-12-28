# Guides

[Block MCP tool calls](block-mcp-tool-calls.md) · [Detect tool definition changes](detect-mcp-tool-drift.md) · [Verify MCP decisions offline](verify-mcp-decisions-offline.md)

## Operational Patterns

*   [**Operator Proof Flow**](operator-proof-flow.md): Follow one compact path from MCP transcript ingest to shipped `C2` pack evaluation to offline release verification.
*   [**Gateway Pattern**](gateway-pattern.md): Reference architecture for deploying Assay as a runtime policy enforcement point (PEP) or sidecar. Use this for production traffic filtering.

## Integration Guides

*   [**CI/CD Integration**](../getting-started/ci-integration.md): Configuring Assay in GitHub Actions, GitLab CI, and other pipelines.
*   [**Self-Correction**](../mcp/self-correction.md): Implementing runtime policy checks within MCP clients.
*   [**OpenTelemetry & Langfuse**](otel-langfuse.md): Reuse existing traces for deterministic replay, policy gates, and evidence bundles.
