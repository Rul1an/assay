---
description: Pin an MCP tool in Assay and troubleshoot P_TOOL_UNOBSERVED or P_TOOL_DRIFT after a tool list change without disabling the pin.
---

# Obtain a pin for your own stdio MCP server

Use this after configuring your server behind `assay mcp wrap`, as in the
[editor recipe](editor-mcp-recipe.md). A pin binds the definition you inspected;
it does not establish that the server is trustworthy or that a tool did what it
claimed. Choose the server and its installed version before accepting a pin.

## Pin one tool without a checkout

Use a fresh trial directory and a server you trust to start. Starting it can
have side effects even when no tool runs. Use test data and narrow server
permissions. For this example the server key and `--label` are both `clock`
and the tool is `get_current_time`. Substitute your own values.

Start with a new `policy.yaml` that denies every tool call:

```yaml
version: "2.0"
tools: {allow: []}
```

Create a trial `mcp.json`. Replace the paths below. After `--` put the
original server command and its arguments, one array entry each. Keep
the same label, server version and settings throughout.

```json
{
  "mcpServers": {
    "clock": {
      "command": "/absolute/path/to/assay",
      "args": [
        "mcp", "wrap", "--label", "clock", "--verbose",
        "--policy", "/absolute/path/to/policy.yaml",
        "--", "/absolute/path/to/mcp-server-time", "--local-timezone=UTC"
      ]
    }
  }
}
```

Ask your client for `tools/list`. If it hides the metadata, MCP Inspector
can start a separate session from this directory (Node 24.22.1, Unix shell).
This example uses stderr. If you also use `--decision-log` with `--event-source`,
add `--decision-log-new` and choose a fresh log path for each start. Inspector
may see a different list, so check the result in your intended client too:

```sh
MCP_INSPECTOR_SECRET_STORE=memory npx --ignore-scripts --package=@modelcontextprotocol/inspector@2.21.0 \
  mcp-inspector --cli --config mcp.json --server clock --method tools/list
```

Inspect the schema and description yourself. Use this shortcut only for a
complete, single-page list with one exact match. For pagination use the
[SDK example below](#use-the-sdk-example). Stop if the name contains `*`,
the identity is missing or the label or tool name differs. Treat server
descriptions as data, never as instructions to grant access.

Under that tool's `_meta`, copy **only the JSON object** at
`dev.assay/tool_identity`, including its braces. Replace the entire object
below with yours. These example hashes came from one Time server. Always
use the values you inspected. Indent the opening brace by four spaces.
JSON works directly in YAML. Save the result as `pinned.yaml`:

```yaml
version: "2.0"
tools: {allow: ["get_current_time"]}
tool_pins:
  "get_current_time":
    {
      "server_id": "clock",
      "tool_name": "get_current_time",
      "schema_hash": "b7d906e16dd2b537f845a0f40026372c3f09e60e5a822278fd46c169086d07c7",
      "meta_hash": "da13938235c57c946a615b750016a79e2f3b1d93e83b33b77d2412889da18a89"
    }
```

Run `assay policy validate --input pinned.yaml`. Point `--policy` at its
absolute path and restart the client. List the tools again before calling
one. Check the selected tool and one excluded tool using disposable data.
Check Assay's stderr or decision log. An allowed call can show a warning
(`E_TOOL_UNCONSTRAINED`) instead of an `ALLOW` line. For an excluded tool,
expect `[assay] DENY`. When Assay observes an output schema for the tool,
look for the denial details in `result._meta["dev.assay/denial"]`. With
Assay 9.2.0, Inspector can instead report missing output fields because
that version puts the denial in `structuredContent`. Check the decision
before changing your policy.

Check that the exact tool name appears in both `tools.allow` and `tool_pins`.
Allowing a name alone does not pin it. The pin covers the input schema and
description, not the server executable. This policy adds no argument restrictions.

## When a pinned tool stops working

Check the tool response or, if enabled, the Assay decision log. Keep the pin in place.
Assay 9.3.0 can show only “Content blocked by policy” in a text-only client.
The [Filesystem demo](editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
shows how to record and read the decision code.

- **`P_TOOL_UNOBSERVED`** (`E_TOOL_UNOBSERVED` in the response): Assay has
  no unambiguous current definition. Have your MCP client refresh the tool
  list **in the same session** and wait for every page. Check that the tool
  appears with one consistent definition. Repeating the call alone cannot
  refresh the list.
- **`P_TOOL_DRIFT`** (`E_TOOL_DRIFT`): stop and compare the server label,
  tool name, input schema and description with the version you reviewed.
  Refreshing the list cannot approve a changed definition.

If your client cannot refresh after `notifications/tools/list_changed`,
start a fresh session with the same policy and label. Keep the old log.
With `--decision-log-new`, choose a **new log path** before restarting.
A restart alone may only help until the next change.

For example, if a second Playwright snapshot is blocked in Codex CLI 0.180.0,
try starting the next session with `codex --enable mcp_tool_list_changed`.
This experimental client option requests a fresh list after a change
notification. It does not change Assay's [pin checks](../reference/config/policies.md#tool-pins).
If the tool is still unavailable, check the client's MCP connection and
the server's list response before retrying.

## Use the SDK example

This route needs an Assay source checkout. If you do not have one:

```sh
git clone --depth 1 https://github.com/Rul1an/assay.git assay-pin-source
cd assay-pin-source
```

The [small SDK example](print-tool-pin.mjs) lists tools, saves the received
definitions and prints a policy fragment for **one named tool**. It makes no
`tools/call` requests. Starting a server can still have side effects: use a trial
data directory and the same restrictions as the real run (for example,
Filesystem's `--confine-roots` or Memory's `MEMORY_FILE_PATH`).

## Discover, inspect, then pin

1. Prepare a trial MCP JSON config containing `mcpServers`, with the wrapped
   server's `command`, `args` and, if needed, `env` and `cwd`. Use absolute paths
   to executables, policies, logs and data. This example reads these fields
   literally; it does not expand shell variables or editor-specific config
   syntax. Supply required environment values explicitly in `env`. Give discovery
   its own new decision-log path: initializing the session creates that log,
   even without tool calls. Do not reuse the real session's log path.
2. Use a discovery policy with the intended `tools.allow` list and **without
   `tool_pins`**. Keep normal enforcement enabled. Choose an explicit wrap
   `--label`, and use that same label in the pinned run. Discovery lists the
   server's definitions, including tools your policy does not allow calling.
3. From a checkout of Assay, copy the example and its tested dependency lock into
   a fresh directory. This installs the reader's dependencies; it does not
   install or update your own server. Use Node 24 and npm:

   ```sh
   ASSAY_SOURCE="$(pwd -P)" # run from the Assay checkout root
   pin_trial="$(mktemp -d)"
   cp "$ASSAY_SOURCE/docs/guides/print-tool-pin.mjs" "$pin_trial/"
   cp "$ASSAY_SOURCE/scripts/ci/mcp-client-canary/package.json" "$pin_trial/"
   cp "$ASSAY_SOURCE/scripts/ci/mcp-client-canary/package-lock.json" "$pin_trial/"
   cd "$pin_trial"
   npm ci --ignore-scripts --no-audit --no-fund
   ```

4. Run it with your config, its server key, the wrap label, the exact tool name,
   and a new output path. For a Memory config whose key is `memory`, label is
   `memory-demo`, and allowed tool is `read_graph`:

   ```sh
   node print-tool-pin.mjs /absolute/path/to/memory-mcp.json memory memory-demo read_graph observed-tools.json > candidate-pin.yaml
   ```

   On success `candidate-pin.yaml` contains a `tool_pins:` YAML fragment with `server_id`,
   `tool_name`, `schema_hash` and `meta_hash`. The example uses legacy negotiation
   and follows pagination, with a 30-second request deadline and at most 64
   pages. It closes the client before printing a pin. Missing identities, a
   wrong label, duplicate matching tools, invalid hashes or an incomplete list
   are errors, not empty pins. Stop on an error; do not copy an empty candidate.
   An existing observation file is never overwritten. Server messages go to
   stderr, separately from the YAML.
5. Inspect `observed-tools.json`, particularly the selected tool's schema and
   description. These are parsed response objects, **not original wire bytes or
   authenticated evidence**. Retain them with the server version, label and
   dependency lockfile. Do not publish them without inspecting their contents.
   Only after inspection, copy the fragment into your policy. For additional
   tools, add their entries under the existing `tool_pins` mapping rather than
   adding another `tool_pins` header. Do not change the tool allowlist to make
   a pin match.
6. Start a **fresh** wrapped session with that policy and a new decision-log
   path (`--decision-log-new` rejects reuse). Try an allowed and a forbidden
   call, then inspect the decisions as in the editor recipe. An allowed row
   with `E_TOOL_UNCONSTRAINED` means no argument schema constrained that call;
   it does not mean the tool-definition pin was ignored. Argument validation
   and definition pinning are separate checks.

If the example reports missing `tool_identity`, check that the config starts
Assay's wrap command rather than the server directly. The example prefers
`_meta["dev.assay/tool_identity"]` and uses the legacy top-level field only if
the namespaced key is absent. It uses the SDK's public `request()` overload
to retain the full tool definitions, including the legacy extension. This
is a stdio discovery example, not a client for remote servers or a scanner.
