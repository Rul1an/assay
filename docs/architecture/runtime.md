# Runtime enforcement (Proxy + Server)

Assay enforces MCP policies in two runtime paths:

- **Proxy**: `assay mcp wrap --policy <POLICY> -- <SERVER_CMD...>`
- **Server**: `assay-mcp-server --policy-root <DIR>`

Both paths call the **same core evaluation API**:
`assay_core::mcp::policy::McpPolicy::evaluate(...)`

This guarantees that:
- `assay coverage` / `assay validate` logic matches runtime enforcement
- one policy file works consistently in CI and production

---

## Decision outcomes

The engine returns one of:

- `Allow`
- `AllowWithWarning` (typically `E_TOOL_UNCONSTRAINED` in warn mode)
- `Deny` with a structured contract (includes `error_code`)

---

## Deny response structure

For a policy denial from `assay mcp wrap`, check `result.isError` first.
In Assay 9.4.0 and later, clients that show only `result.content` get a short explanation for known
denials, for example `Content blocked by policy: E_TOOL_NOT_ALLOWED. Tool is not in the allowlist.`
The wrapper uses fixed text here so it does not repeat arguments or schema
errors that may quote them. When redaction removes the cause of pin drift,
the message says only that the identity differs. Use the structured contract
for automation. Its error code can differ from the decision log's reason
code (for example, `E_TOOL_DRIFT` and `P_TOOL_DRIFT`).

Since Assay 9.3.0, if the wrapper has observed an `outputSchema` for the
tool, it puts the denial contract in `result._meta["dev.assay/denial"]`.
This keeps the client from validating a policy denial as tool output.

If that key is absent, check `result.structuredContent` for the denial
contract. This covers older releases and tools without an observed output
schema. Some clients expose this field as `structured_content`. If your
client drops `_meta`, run the wrapper with `--verbose` to see the reason
on stderr or check the decision log if enabled. Missing details do not
imply that the call was allowed.

The contract contains:

- `status: "deny"`
- `error_code: <E_...>`
- `tool: <tool name>`
- optional details such as schema violations

Example (simplified):

```json
{
  "status": "deny",
  "error_code": "E_ARG_SCHEMA",
  "tool": "read_file",
  "violations": [
    { "path": "/path", "message": "..." }
  ]
}
```

---

## Error code mapping

Runtime uses the same canonical codes as CLI:
- `E_TOOL_DENIED`
- `E_TOOL_NOT_ALLOWED`
- `E_ARG_SCHEMA`
- `E_TOOL_UNCONSTRAINED`
- `E_RATE_LIMIT`
- `E_POLICY_INVALID`

---

## Operational guidance

- Use `enforcement.unconstrained_tools: warn` in development to catch missing schemas without breaking flows.
- Use `deny` in production hardened environments.
- Prefer `additionalProperties: false` in schemas to prevent hidden/extra arguments.
- Keep `$ref` scoped to `#/` only (no remote refs).
