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

CI runs this example with the latest release and with the current code, for MCP 2025-11-25
and 2026-07-28. It has not been tried against a hosted service.
