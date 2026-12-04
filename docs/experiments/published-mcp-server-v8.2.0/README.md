# MCP stdio on the published v8.2.0 server

On macOS arm64, MCP client SDK 2.4.0 with Node 24.22.1 negotiated
`2025-11-25` in legacy mode and `2026-07-28` in both automatic and pinned
mode. All three listed the same six tools. The wire recording below interleaves
the two revisions and calls each tool once under each revision. Modern
discovery and listing returned `ttlMs: 0` and `cacheScope: "private"`.

The [receipt](../../../crates/assay-mcp-server/tests/fixtures/published-stdio-v8.2.0/receipt.json) also records a separate enforcing-proxy run against
a fixture upstream. An allowed call reached the upstream once. An incomplete
listing produced `manifest_current_observation_incomplete` and the upstream
received only the list request. These measurements cover local stdio on the
downloaded Apple Silicon product. Editor discovery, remote transports and
official conformance require separate evidence.

## Replay the wire recording

From a checkout containing this proof, set `server` to the absolute path
of the executable extracted from the [macOS arm64 release archive](https://github.com/Rul1an/assay/releases/download/v8.2.0/assay-v8.2.0-aarch64-apple-darwin.tar.gz).
Check the archive and executable against the hashes below. Use the policy
fixtures from [v8.2.0](https://github.com/Rul1an/assay/tree/v8.2.0/crates/assay-mcp-server/tests/fixtures/legacy_wire/policies).
The following commands run from the repository root:

```sh
proof=docs/experiments/published-mcp-server-v8.2.0
"$server" --policy-root crates/assay-mcp-server/tests/fixtures/legacy_wire/policies \
  < "$proof/client.sent" > replay.stdout
cmp "$proof/server.stdout" replay.stdout
```

A successful comparison covers all 16 replies, in order. The capture includes
the public fixture inputs and server replies.

| Item | SHA-256 |
| --- | --- |
| assay-v8.2.0-aarch64-apple-darwin.tar.gz | `aa151733ad702fd53015b8114d97bbc08e72754252530b8080b3c4707ab8f27a` |
| Extracted assay-mcp-server | `2047c0aaef74b597e784a5addcaac486952f07a50fa6275c7b18697268edbe4c` |
| [receipt.json](../../../crates/assay-mcp-server/tests/fixtures/published-stdio-v8.2.0/receipt.json) | `5f20132de7e078e4fb7b5753fd93ab5072673754b69d44ae4689f3556a026a76` |
| [client.sent](client.sent) | `b67abd3b7b84af758bdd7d06c2814e39f13c87ed8fc4e93c6b470b30fa8b2da2` |
| [server.stdout](server.stdout) | `169c3e8ca24100cf683052bee947687a4e836e3f39e4832045c2e9823ebb1d3f` |
