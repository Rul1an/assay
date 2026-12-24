# Put Assay in front of a remote MCP server

`assay mcp wrap` checks the tool calls of a server it starts itself. A remote server is
an address, not a program. The small relay in this directory fills the gap: Assay
starts the relay, and the relay talks to the remote server.

```
your MCP client  ->  assay mcp wrap  ->  relay.mjs  ->  https://mcp.example.com/mcp
```

A call your policy denies stops at Assay. The remote server never receives it.

## See it happen

You need `assay` 9.1.0 or later ([install](../../docs/getting-started/installation.md)),
Node.js 24 with npm, and git. A stand-in plays the remote server on your own machine, so
there is no account or key.

```sh
git clone --depth 1 https://github.com/Rul1an/assay.git
cp -R assay/examples/remote-mcp-server assay-remote
cp assay/scripts/ci/mcp-client-canary/package*.json assay-remote/
cd assay-remote
npm ci --ignore-scripts --no-audit --no-fund
node demo.mjs
```

```text
== without Assay
list_notes: groceries, holiday
delete_note: deleted groceries
the remote server ran: list_notes, delete_note

== with Assay
list_notes: groceries, holiday
delete_note: refused
the remote server ran: list_notes
the decision log says: list_notes allow, delete_note deny
```

## Use it with your own server

Stay in the `assay-remote` directory from the steps above. It has the relay and the
packages it needs.

1. In `policy.yaml`, replace `list_notes` with the names of the tools you allow. Assay
   refuses every other tool.

   ```yaml
   version: "2.0"
   name: remote-notes
   tools:
     allow: [list_notes]
   ```

2. Add this server to your MCP client. Use full paths, and put your server's address
   after `--event-source` and at the end.

   ```json
   {
     "mcpServers": {
       "notes": {
         "command": "assay",
         "args": [
           "mcp", "wrap",
           "--policy", "/full/path/assay-remote/policy.yaml",
           "--label", "notes",
           "--event-source", "https://mcp.example.com/mcp",
           "--decision-log", "/full/path/assay-remote/decisions.ndjson",
           "--", "node", "/full/path/assay-remote/relay.mjs", "https://mcp.example.com/mcp"
         ],
         "env": { "REMOTE_MCP_TOKEN": "${REMOTE_MCP_TOKEN}" }
       }
     }
   }
   ```

3. Set `REMOTE_MCP_TOKEN` in the shell and start your client from there. Claude Code
   replaces `${REMOTE_MCP_TOKEN}` with that value. Another client may do this differently,
   so check its documentation. Leave the `env` line out if your server needs no token.
   Never put the token in `args`: other programs on your machine can read those.
4. Remove the entry that connects your client to the same server directly. Assay only sees
   the calls that go through it.
5. Ask for one allowed and one refused tool. `decisions.ndjson` gets a row for each, with
   `allow` or `deny`.

To notice when the server changes a tool, [pin its definition](../../docs/guides/own-server-pins.md).
The script in that guide does not replace `${REMOTE_MCP_TOKEN}`. Put the token itself in the
trial config you make for it, let only your own account read that file (`chmod 600`), and
delete it afterwards.

## Give the log to someone else

On macOS and Linux, Assay can put a decision log in a package that another person checks on
their own machine. They do not need your server, your token or a network connection.

Stay in the `assay-remote` directory. Use the `decisions.ndjson` your client filled, or let
the demo write one:

```sh
node demo.mjs decisions.ndjson
```

Read the log first, because all of it goes into the package. It holds tool names, times and
your server's address. With some policy rules, such as `restrict_scope`, it also holds values
from the calls. Then make the package:

```sh
assay evidence prepare-incident-package --decision-log decisions.ndjson --out incident.tar
```

Neither command replaces an existing file, so choose a new name the next time.

Send `incident.tar`. The other person needs `assay` 9.1.0 or later and runs:

```sh
assay evidence verify-incident-package incident.tar
```

Both steps print a report. It counts the decisions but does not list them. The list is in the
package, in the file under `objects/`. In the report:

- `outcome` is `package_verified` when the parts of the package match each other. After a
  change or a broken download it is `package_refused`.
- `units`, under `counts`, is the number of decisions in the log.
- `artifact_sha256` is the same in both reports when you both have the same file. Send yours
  separately, so the other person can compare.
- The dates and the name `illustrative-reader` under `verification_context` are fixed example
  values. They say nothing about your session. You can
  [agree on your own values](../../docs/guides/agent-golden-path.md#2-agree-a-context-before-preparation)
  first.

A verified package does not show who made it, or that its log is complete. If someone changes
the log or takes rows out, and then makes a package, that package is verified too.

Keep a separate log for each server address. One log can hold many sessions, but a log with
two addresses is refused with `input_shape`.

## Read it with care

- The relay sends a bearer token you already have. It cannot log in for you, so a server
  that only accepts an OAuth login does not work with it.
- Each row in the decision log names the address after `--event-source`. That is what you
  configured. It does not prove which server answered.
- `allow` means that Assay passed the call on. It does not prove that the tool ran. If the
  server is unreachable, the row still says `allow` and your client gets an error.
- The relay does not follow a redirect to another host or port, so your token does not
  go there. If you see an error such as `HTTP 307` or `HTTP 308`, look up the server's new
  address and put it in your configuration yourself.
- The address is written to the decision log, and other programs can read it, just like
  the rest of `args`. If your server needs a key inside the address, such as `?key=...`,
  this setup does not keep that key secret.
- The relay sets no time limit on a call. If the server accepts a call and never answers,
  your client decides how long to wait.

CI runs this example, with the package, on Linux with the latest release and with the current
code, for MCP 2025-11-25 and 2026-07-28. That uses the stand-in server.

On 24 December 2026 the relay and the package were also tried by hand, once, against two hosted
servers that need no token: Microsoft Learn and Cloudflare's documentation server. Both worked
with both protocol versions, with Assay 9.1.0 on macOS. A hosted server that needs a token has
not been tried.
