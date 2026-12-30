---
title: Check MCP tool calls in Claude Code, Codex and Cursor
description: Run a local MCP server through Assay. Try a read, block a write, inspect the decision log and troubleshoot pinned tools.
---

# Editor MCP Recipe: policy-enforcing MCP in Claude Code, Cursor, Codex

Coding agents are MCP clients. You can put Assay between the agent and the MCP
servers it uses by wrapping each server with `assay mcp wrap`, so each routed
`tools/call` request is checked against your policy. No bespoke plugin is needed; you only change the
server command in the agent's standard MCP config.

**First time here?** [Try the Filesystem demo](#try-the-filesystem-server-with-claude-code)
without a model or plugin. Already have a server? Go to the [wrap command](#the-wrap-command)
or [troubleshoot a blocked pinned tool](own-server-pins.md#when-a-pinned-tool-stops-working).

## Install the Claude Code plugin

The marketplace plugin packages Assay's six MCP review tools and the
`assay-golden-path` skill. It does **not** package either required binary: the skill
uses the `assay` CLI, and the review tools use `assay-mcp-server`. The plugin does
not invoke a target tool or enforce another MCP server by itself.

A CLI archive produced by this release workflow contains `assay-mcp-server` beside `assay`
(`assay-mcp-server.exe` on Windows). With that extracted directory on `PATH`,
the plugin command `assay-mcp-server` resolves from the same directory as `assay`.
CLI archives published before this packaging contain `assay` only; use the pinned
`cargo install` below for those.

From the project where Claude Code should use Assay:

```bash
# 1. Install both prerequisites and confirm they are on PATH.
cargo install assay-cli --version 9.4.0 --locked
cargo install assay-mcp-server --version 9.4.0 --locked
assay version
assay-mcp-server --version

# 2. Add Assay's marketplace and install the plugin for this project.
claude plugin marketplace add Rul1an/assay
claude plugin install assay@assay --scope local

# 3. Verify that the installed plugin can start the server.
claude mcp list
# assay-editor-plugin-install-commands:end
```

Restart Claude Code after installation, then ask it to use
`assay:assay-golden-path`. The skill carries its contract and the three fixtures it
needs from the isolated plugin cache. Python is optional for steps 1-5; only the
protected-action simulation in step 6 runs the bundled Python fixture.

The plugin starts `assay-mcp-server --policy-root .`. The `.` is resolved from the
working directory supplied by the host; project scope does not by itself prove that
the host selected the project root. If it did not, override the Assay entry in
project MCP configuration with an explicit absolute `--policy-root`; do not edit
the installed plugin cache.

### Update and inspect stale state

Plugin updates may activate immediately. If the current session still shows stale plugin state, run `/reload-plugins` in Claude Code or restart the session before inspecting.

```sh
claude plugin marketplace update assay
claude plugin update assay@assay --scope local
claude plugin list --json
```

The JSON listing exposes the installed cache version and path. If an update still
shows old bytes, remove and reinstall `assay@assay` rather than modifying the cache.

### Diagnose the layer that failed

| Observation | Layer | Next step |
|---|---|---|
| `assay@assay` is absent from `claude plugin list --json` | Plugin installation | Add/update the `assay` marketplace, then install the local-scope plugin. |
| The skill cannot run `assay version` | CLI prerequisite | Run `command -v assay`, install `assay-cli` on `PATH`, then restart Claude Code. |
| `claude mcp list` reports a spawn or command failure | Binary prerequisite | Run `command -v assay-mcp-server`, install it on `PATH`, then restart Claude Code. |
| The server connects but reports a missing policy | Project policy root | Start Claude Code from the project or configure an explicit absolute `--policy-root`. |
| `assay_policy_decide` returns `allowed=false` | Assay policy verdict | Inspect the matched rule and change the proposed action or the reviewed policy. This is not an installation failure. |

A missing plugin, failed process spawn, or unavailable policy is never a clean Assay
verdict. The server is local stdio and needs no network or transport authentication,
but installing it does not prove provider execution or external side effects.

Maintainers can exercise the bounded, disposable installation contract without
touching their normal Claude configuration:

```sh
bash scripts/ci/test-claude-plugin-install.sh --self-test
```

## Install Assay's review tools

The repository ships project configuration for the six tools exposed by the
standalone `assay-mcp-server` binary. Install that binary on `PATH`, then open the
repository in your client:

```bash
cargo install --path crates/assay-mcp-server --locked
```

- Claude Code reads `.mcp.json` from the repository root.
- Cursor reads `.cursor/mcp.json`.
- Codex users can add the equivalent entry to project `.codex/config.toml` or
  user `~/.codex/config.toml`:

```toml
[mcp_servers.assay]
command = "assay-mcp-server"
args = ["--policy-root", "."]
```

The server is local stdio and needs no network or transport authentication. It
evaluates policy and trace inputs supplied to its tools; it does not invoke or
enforce the target MCP tool call. `--policy-root .` resolves policy paths against
the server process's working directory. If a host uses another directory, set an
explicit local policy root in that client's uncommitted user or project
configuration.

The release build exposes `assay_check_args`, `assay_check_sequence`,
`assay_policy_decide`, `assay_check_coverage`, `assay_explain_trace`, and
`assay_server_identity`.
`assay_test_outbound` is test-feature-only and is not part of the release surface.
Plain stdio mode exposes these review tools; it does not imply the separate
`proxy-enforce` mode is active.

The rest of this guide covers a different surface: wrapping a real MCP server so
Assay can enforce its tool calls at the protocol boundary.

## The wrap command

```bash
assay mcp wrap --policy policy.yaml -- <real-mcp-server-command> [args...]
```

Key options:

| Option | Effect |
|--------|--------|
| `--policy <PATH>` | Policy file (default `assay.yaml`) |
| `--dry-run` | Observation only. A call the policy would deny is still forwarded to the server. |
| `--verbose` | Print decisions to stderr |

Use the command above for enforcement. To try `--dry-run`, use a disposable mock
server. A real server can act on a forwarded call.

## Try the Filesystem server with Claude Code

[Preview the list-only policy](https://getassay.dev/playground/?example=list-new) without installing anything.
The playground shows an argument check. The recipe below also pins the tool definition and records the wrapper’s decisions.

Use a POSIX shell, Node.js 24 with npm and the
[Assay 9.4.0 CLI](https://github.com/Rul1an/assay/releases/tag/v9.4.0) on
`PATH`. For the interactive route, sign in to Claude Code. The model-free
route uses Python 3. No repository checkout or editor plugin is required. From a new terminal:

```sh
assay version   # Check that this prints 9.4.0 before continuing.
trial=$(mktemp -d)
cd "$trial"
mkdir files
printf 'hello\n' > files/note.txt
npm install --prefix . --save-exact --no-audit --no-fund \
  @modelcontextprotocol/server-filesystem@2.4.0 @modelcontextprotocol/server@2.4.0 zod@4.6.7

cat > policy.yaml <<'YAML'
version: "2.0"
name: filesystem-demo
tools:
  allow: [list_directory]
tool_pins:
  list_directory:
    server_id: filesystem-demo
    tool_name: list_directory
    schema_hash: b82677a25149a3481a3c05f4b769b1c6496911bac868335e54170e09c24d1e66
    meta_hash: 84269f4112b7b01d224f3b629f221c26674334d8ebc7a60cd7fbe2fafbd34b44
YAML

node - "$(command -v assay)" <<'JS'
const fs = require('node:fs');
const path = require('node:path');
const args = [
  'mcp', 'wrap', '--policy', path.resolve('policy.yaml'), '--label', 'filesystem-demo',
  '--event-source', 'assay://demo/filesystem', '--decision-log', path.resolve('decisions.ndjson'),
  '--decision-log-new', '--', process.execPath,
  path.resolve('node_modules/@modelcontextprotocol/server-filesystem/dist/index.js'),
  '--confine-roots', fs.realpathSync('files')
];
fs.writeFileSync('files-mcp.json', JSON.stringify({mcpServers: {files: {command: process.argv[2], args}}}));
JS
cd files
pwd -P
```

Choose one route per fresh setup. For a **model-free replay**, save
[filesystem-replay.py](filesystem-replay.py) in the trial directory next to
`files-mcp.json`. From `files/`, run:

```sh
(cd .. && python3 filesystem-replay.py)
```

The replay offers the parent as its workspace root. It checks two successful
listings around a denied write, then checks the server’s refusal to list the
parent. A failed check exits with an error.

For the **interactive route**, start Claude Code from `files/`. The Filesystem server’s `--confine-roots` option
keeps access within the physical directory passed to it, even when a client
offers the parent as its workspace root. The policy, configuration and decision
log live in that parent.

```sh
claude --strict-mcp-config --mcp-config ../files-mcp.json --tools ""
```

Check that `files` is connected in `/mcp`. Give Claude the absolute path printed
by `pwd -P`. Ask it to use the Filesystem tools to list
that directory, try `write_file` once to create `new.txt` there, then list it
again. Approve the MCP calls if prompted so they reach Assay.

To check the directory boundary, ask for a listing of the parent by its
absolute path during the session. Assay allows `list_directory`; the Filesystem
server should return an access error. Check the tool response for that error. This optional call adds one more
`list_directory allow` row to the log.

Exit Claude and inspect the decisions from the same shell:

```sh
node -e 'for (const l of require("node:fs").readFileSync("../decisions.ndjson","utf8").trim().split("\n")) { const d=JSON.parse(l).data; console.log(d.tool, d.decision, d.reason_code, d.tool_definition_digest) }'
ls
```

Expect `list_directory allow`, `write_file deny P_TOOL_NOT_ALLOWED`, then
`list_directory allow`. Both reads should show `note.txt`; the directory should
still contain only that file. A client-side refusal never reaches Assay. If a
row is missing, check the client's tool permission and connection. To repeat,
start in a fresh directory: `--decision-log-new` refuses an existing log.

The decision records permission to forward. To check its tool-definition digest
later, retain the observed tool list and the server label alongside the log.
The Assay release in this walkthrough adds a top-level `tool_identity` to
entries in the tool list. New builds also emit the same value under
`_meta["dev.assay/tool_identity"]`; prefer that key when present.
Its `server_id` comes from `--label`. Its `schema_hash` and `meta_hash` supply the pin values.
For another server, use the [pin-extraction example](own-server-pins.md)
to list definitions without tool calls, inspect them, and start a fresh pinned session.
The pin above binds the schema and description of
`list_directory` for the package versions installed above. Keep the generated `package-lock.json`
and use `npm ci` to repeat the installation with the same dependency tree. `assay mcp config-path claude` points to Claude
Desktop's configuration; use the explicit config above for Claude Code.

## Claude Code

In your project MCP config, set the server's command to the wrapped form:

```json
{
  "mcpServers": {
    "files": {
      "command": "assay",
      "args": ["mcp", "wrap", "--policy", "/absolute/path/to/policy.yaml", "--",
               "<real-mcp-server>", "<server-args>"]
    }
  }
}
```

## Cursor

In `.cursor/mcp.json`, same shape:

```json
{
  "mcpServers": {
    "files": {
      "command": "assay",
      "args": ["mcp", "wrap", "--policy", "/absolute/path/to/policy.yaml", "--",
               "<real-mcp-server>", "<server-args>"]
    }
  }
}
```

## Codex

In a trusted project's `.codex/config.toml` or your `~/.codex/config.toml`,
replace the server's original entry. Substitute the absolute paths below.
Keep the original server command and its arguments after `--`.
`assay mcp config-path` does not discover Codex config.

```toml
[mcp_servers.files]
command = "assay"
args = ["mcp", "wrap", "--policy", "/absolute/path/to/policy.yaml", "--",
        "/absolute/path/to/server", "server-argument"]
```

If a pinned tool works once and then stops, [check the decision code](own-server-pins.md#when-a-pinned-tool-stops-working).

## Remote servers

This recipe wraps a server that runs on your machine. To guard a server you reach at an
address, let Assay wrap a small relay:
[put Assay in front of a remote MCP server](https://github.com/Rul1an/assay/tree/main/examples/remote-mcp-server).

This recipe uses local stdio. In v8.1.1, `assay-mcp-server` negotiates the handshake
revisions `2024-11-05`, `2025-06-18`, and `2025-11-25`. That release returns JSON-RPC
error `-32022` for a request declaring `2026-07-28`. See the [protocol revision
table](../mcp/protocol-era-parity.md) for the server and proxy behavior in later versions.

The transport in this recipe is stdio. Assay does not provide a remote HTTP endpoint for
the wrapped server. [#2358](https://github.com/Rul1an/assay/issues/2358) records the
scope of the protocol update.

## Honest limits

- `assay mcp wrap` enforces policy at the MCP protocol boundary (which tools, which
  arguments). It is the protocol-level complement to kernel-level containment, not a
  replacement for it, and not a prompt-injection defense.
- Least privilege still applies: scope the wrapped server's filesystem and network
  access, and grant more only when needed.

See also: [Coding-Agent Governance](coding-agent-governance.md), [ADR-036](../architecture/ADR-036-editor-mcp-wrap-recipe.md).
