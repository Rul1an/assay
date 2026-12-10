# MCP Quick Start

Add a policy gate to a stdio MCP server on macOS or Linux.

The wrap steps below are Unix. We ship an `x86_64-pc-windows-msvc` archive; this
page does not give a Windows walkthrough because the example policy requires
paths matching `^/tmp/assay-demo/.*`. A Windows path kept under that same
policy is denied by the policy, not by Unix path syntax.

## Prerequisites

- Assay CLI: install from a verified channel documented in the [installation guide](../getting-started/installation.md)
- Working directory: run from a source checkout or an extracted CLI release archive (`assay-<version>-<target>`, which contains `examples/mcp-quickstart/`; the server-only archive does not)
- An MCP server using the supported stdio JSON-RPC interface; verify compatibility with your server and protocol version
- An MCP authorization policy that names your server's own tools, saved as `policy.yaml` (Step 2 shows the format)
- For the pinned Filesystem trial: Node.js 24 with npm, as listed in the [editor MCP recipe](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
- For the bundled offline mock: Python 3

## Add Assay to Cursor, Claude Desktop, Windsurf, or Zed

### Cursor

Assay has a built-in helper for Cursor:

```bash
assay mcp config-path cursor
```

That command prints the detected config location plus a ready-to-paste `mcpServers` entry.

### Claude Desktop

Assay has a built-in helper for Claude Desktop:

```bash
assay mcp config-path claude
```

That command prints the detected `claude_desktop_config.json` location plus a ready-to-paste `mcpServers` entry.

### Windsurf

The MCP configuration location depends on the installed host version and selected agent.
Open the actual MCP configuration through the host's settings or MCP panel, using the
[current vendor instructions](https://docs.windsurf.com/windsurf/cascade/mcp) for that version.
The vendor page distinguishes legacy Cascade from Devin Local; do not assume they share a
configuration file. For a host configuration using `mcpServers`, add the stdio entry below.
The host must be able to find `assay` and your server's command on its PATH; otherwise use absolute paths.
Replace the server placeholders below and set the policy path to an existing file. For a concrete
Filesystem command with pinned dependencies and `--confine-roots`, use the
[pinned Filesystem trial](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code).

```json
{
  "mcpServers": {
    "my-server": {
      "command": "assay",
      "args": [
        "mcp",
        "wrap",
        "--policy",
        "/path/to/policy.yaml",
        "--",
        "<real-mcp-server>",
        "<server-args>"
      ]
    }
  }
}
```

### Zed

Zed stores custom MCP commands under `context_servers` in the settings JSON:

```json
{
  "context_servers": {
    "my-server": {
      "command": "assay",
      "args": [
        "mcp",
        "wrap",
        "--policy",
        "/path/to/policy.yaml",
        "--",
        "<real-mcp-server>",
        "<server-args>"
      ]
    }
  }
}
```

Assay only auto-detects Cursor and Claude Desktop (`assay mcp config-path claude`) today. The wrapped command can be configured in clients that support a stdio subprocess. Host configuration, executable paths and protocol compatibility still need checking in that client. Keep Claude Code and Codex static MCP configuration separate; see the [editor MCP recipe](../guides/editor-mcp-recipe.md).

## Step 1: Wrap Your Server

```bash
assay mcp wrap --policy policy.yaml -- your-mcp-server
```

Tool calls routed through this wrapper are checked before forwarding to its child server.
In normal enforcement mode, blocked calls are not forwarded. This does not cover calls made outside the wrapper or the explicit `--dry-run` mode.

### Try with the filesystem server

For the real Filesystem server, use the [pinned Filesystem trial](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code).
It allows and pins `list_directory`, confines the server with `--confine-roots`, writes a decision
log, and offers a model-free replay. Keep its generated lockfile for repeat installations.
To see one decision first, offline and without npm, run the bundled mock instead.

From the root of your source checkout or extracted CLI release archive (`assay-<version>-<target>`, which contains `examples/mcp-quickstart/policy.yaml`; the server-only archive does not):

```bash
python3 examples/mcp-quickstart/run.py
```

Expected output:

```text
assay quickstart: PASS
mcp_requests=initialize,tools/list,tools/call
decision=allow tool=read_file
decision_artifact=.assay/quickstart/decisions.ndjson
non_claim=forwarded_to_local_mock_only
```

The runner wraps a local mock that makes no network request and has no external effect, using
`examples/mcp-quickstart/policy.yaml`, and keeps the raw streams under `.assay/quickstart/`.
Its `mcp.stderr.txt` holds the wrapper's `[assay] ALLOW read_file` line. Decision lines print on
stderr only with `--verbose`; without it, a denied call still returns a JSON-RPC deny on stdout.
Missing decision lines are not a clean run. See the [example README](../../examples/mcp-quickstart/README.md).

## Step 2: Write a Policy

A policy is a YAML file that says which tools are allowed and which are denied.
This example shows the format; adapt its tool names and paths to your server:

```yaml
# policy.yaml
version: "2.0"
name: "my-policy"

tools:
  allow: ["read_file", "list_dir"]
  deny: ["exec", "shell", "write_file"]

schemas:
  read_file:
    type: object
    additionalProperties: false
    properties:
      path:
        type: string
        pattern: "^/app/.*"
        not: &invalid_path_components
          pattern: '(^|/)\.{1,2}(/|$)|//|[\\\u0000-\u001F\u007F]'
        minLength: 1
    required: ["path"]

  list_dir:
    type: object
    additionalProperties: false
    properties:
      path:
        type: string
        pattern: "^/app/.*"
        not: *invalid_path_components
        minLength: 1
    required: ["path"]
```

The `pattern` alone would admit `/app/../../etc/passwd`, which starts with `/app/`. The `not`
clause rejects dot and parent components, doubled separators, backslashes and ASCII control
characters, so both tools accept only literal POSIX paths beneath `/app/`. The policy judges the
path string the client sends; the MCP server must enforce its own filesystem boundary when
resolving paths, including symbolic links. The
[quickstart example policy](../../examples/mcp-quickstart/policy.yaml) uses the same clause.

Tool names and argument fields must match what your server returns from `tools/list`. The names
and the `^/app/` path above are illustrative. The Filesystem server names its listing tool
`list_directory`; the pinned trial supplies a policy for that server. To get the exact names
and pin values for your own server, use the [pin-extraction example](../guides/own-server-pins.md).

For MCP authorization, use the policy example above and the [Policy Files](../reference/config/policies.md) reference. The following command generates a runtime-observation policy (`files`, `network`, and `processes`); it is not an MCP authorization policy:

```bash
assay init --from-trace trace.jsonl
```

## Step 3: Add to CI

The GitHub Action reviews Assay evidence bundles it finds in the workspace: it verifies and lints
them and uploads SARIF. It does not read a wrap decision log, and with no bundle present the job
passes with a summary hint. To fail a pull request on a denied privileged action, use the
[privileged-action PR gate](../../examples/privileged-action-gate/pr-gate.example.yml).

```yaml
# .github/workflows/assay.yml
name: Assay Gate
on: [push, pull_request]
permissions:
  contents: read
  security-events: write
jobs:
  assay:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09 # v5.1.0
      - uses: Rul1an/assay-action@v3
```

Or run manually:

```bash
assay ci --config eval.yaml --trace-file traces/golden.jsonl
```

## Step 4: Export Evidence (Optional)

Export a bundle from an existing `profile.yaml` and the inputs that profile names. Basic wrapping does not automatically record that bundle. A wrap decision log becomes an incident package through `assay evidence prepare-incident-package`, which is a different artifact:

```bash
assay evidence export --profile profile.yaml --out evidence.tar.gz
assay evidence verify evidence.tar.gz
```

Check the bundle against the shipped EU AI Act baseline pack. Findings and warnings describe those checks; a successful lint command is not a compliance determination:

```bash
assay evidence lint --pack eu-ai-act-baseline evidence.tar.gz
```

## Step 5: Enable Decision Logging (Optional)

To record policy-decision summaries and structured decision events for traffic observed by this wrapper:

```bash
assay mcp wrap \
  --policy policy.yaml \
  --audit-log audit.ndjson \
  --decision-log decisions.ndjson \
  --event-source "assay://myorg/myapp" \
  -- your-mcp-server
```

| Log | Purpose |
|-----|---------|
| `audit.ndjson` | Tool-call policy decision summaries |
| `decisions.ndjson` | Structured `assay.tool.decision` CloudEvents with event identity and reason codes |

Turn the decision log into an incident package someone else can verify. Agree a
`ContextInput` file before preparation; pass that same file to prepare and to
the receiver. This command is Unix-only (`prepare-incident-package -h` says so).
This is not a count of all calls, not completeness of capture, not proof of what
the server did, and an allow is not proof a human accepted. Server asks
(sampling, elicitation) are kept only with `--request-receipts-out`, in that
sidecar. They are excluded by default; the v6.22.0 `--request-receipts PATH`
prepare option retains that whole file as context without new joins or completeness claims. Observation grades for a
proxy-only wrap session stay `unknown`; that is the evidence limit, not a defect.

The full handoff, the bound `verification_context_sha256`, and the receiver
refusal classes are on the
[own-server path](../guides/agent-golden-path.md#own-server-path-wrap-session-to-an-offline-verified-package).
Do not skip the agreed context: the receiver cannot loosen limits without the
package refusing.

```bash
assay evidence prepare-incident-package \
  --decision-log decisions.ndjson \
  --context context.json \
  --out incident.tar
# Hand over incident.tar and context.json.
assay evidence verify-incident-package incident.tar --context context.json
```

## Step 6: Reuse Existing OTel / Langfuse Traces (Optional)

If your agent stack already emits OpenTelemetry spans, import them instead of recapturing everything:

```bash
assay trace ingest-otel \
  --input otel-export.jsonl \
  --db .eval/eval.db \
  --out-trace traces/otel.v2.jsonl
```

That gives you replayable Assay traces you can reuse in your assertions pipeline.

## Next Steps

- [Pinned Filesystem trial](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
- [Tool names and pins for your own server](../guides/own-server-pins.md)

- [Own-server wrap to offline-verified package](../guides/agent-golden-path.md#own-server-path-wrap-session-to-an-offline-verified-package)
- [Operator Proof Flow](../guides/operator-proof-flow.md)
- [CI Integration Guide](../guides/github-action.md)
- [OpenTelemetry & Langfuse](../guides/otel-langfuse.md)
- [Evidence Store Setup](../guides/evidence-store-aws-s3.md)
- [Full Example](../../examples/mcp-quickstart/)
- [Architecture](../architecture/index.md)
