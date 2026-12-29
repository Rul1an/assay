---
title: Block MCP tool calls in Claude Code, Codex and Cursor
description: Allow list_directory and deny write_file on a local Filesystem MCP server. Check the decision log without a model or API key.
---

# How to block MCP tool calls in Claude Code, Codex and Cursor

Put `assay mcp wrap` between your editor and a local stdio MCP server.
Give it an explicit list of allowed tools. For example, an agent can list
a directory while Assay blocks `write_file` before forwarding it.

This applies only to calls routed through the wrapper. An editor's built-in
file tools, shell commands and a second unwrapped connection remain separate.

[Preview a blocked write in the MCP policy playground](https://getassay.dev/playground/?example=list-new).
Switch from **List only** to **List and write any path** to see how the decision changes.
The playground shows precomputed checks. The walkthrough below runs a real server.

## See a write get blocked

On macOS or Linux, install the [Assay CLI](../getting-started/installation.md).
With Node.js 24, npm and Python 3, follow the
[Filesystem setup and model-free replay](editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code).
Use a new directory. You need network access for installation, but no AI account.
Keep the terminal open for the checks below.

The demo policy allows only `list_directory` and pins its definition.
Omitting the allowlist would leave tools permitted unless another rule denies them.
Keep enforcement on. With `--dry-run`, the write could reach the server.

From the demo's `files/` directory, inspect the log without printing arguments:

```sh
python3 - <<'PY'
import json
with open("../decisions.ndjson") as log:
    for line in log:
        event = json.loads(line)["data"]
        print(event["tool"], event["decision"])
PY
```

| Request | Assay decision | What to check in the replay |
| --- | --- | --- |
| List the folder | `allow` | The listing contains `note.txt`. |
| Create `new.txt` | `deny` | The replay reports `P_TOOL_NOT_ALLOWED`. |
| List again | `allow` | No `new.txt` appeared. |
| List the parent | `allow` | The Filesystem server refuses the path. |

The last row shows why an allow cannot tell you whether an operation succeeded.
The wrapper checks the tool, while the server enforces its directory boundary.

## Route your editor through the same gate

For the Filesystem demo, copy the command and arguments from the generated
`files-mcp.json` into your client's server entry. Keep `--label filesystem-demo`
before `--` so it matches the pin's `server_id`. Without it, the demo rejects
even `list_directory` with `P_TOOL_DRIFT`.

For another server, set the command to `assay` and put
`mcp wrap --policy /absolute/path/to/policy.yaml --` before the original
command and arguments. Use a policy reviewed for that server. If it pins
tools, insert `--label` and the matching `server_id` before `--`.

| Client | Configuration example |
| --- | --- |
| Claude Code | [Project MCP configuration](editor-mcp-recipe.md#claude-code) |
| Codex | [Project or user TOML](editor-mcp-recipe.md#codex) |
| Cursor | [Project MCP JSON](editor-mcp-recipe.md#cursor) |

For a persistent log, provide both `--decision-log` and `--event-source`
as in the demo. When using `--decision-log-new`, pick a new path for each start.
If a request is missing, check the client permissions and connection first.
An editor can decline a request before Assay sees it.

[Investigate a changed tool definition](detect-mcp-tool-drift.md) or
[verify the recorded decisions offline](verify-mcp-decisions-offline.md).
