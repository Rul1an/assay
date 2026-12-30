# Quick Start

Run a local trace check in an empty directory, then try a real MCP server.
Neither exercise needs a model or API key.

## Install

```bash
cargo install assay-cli --version 9.4.0 --locked
```

For exact stdout, exits, upgrade, and rollback behavior, use the [release-pinned agent golden path](../guides/agent-golden-path.md).

## Check a sample trace

With `assay` on your PATH, start in an empty, writable directory.
You don't need a source checkout or any example files.

```bash
assay init --hello-trace
assay validate --config eval.yaml --trace-file traces/hello.jsonl
```

The first command creates `policy.yaml`, `eval.yaml` and `traces/hello.jsonl`.
Expect `Validation OK` and exit code 0 from the second command. This checks
the sample trace against `eval.yaml`. It doesn't start a server or enforce
the policy on a live call.

## Try a real MCP server

On macOS or Linux with Node.js 24, npm and Python 3, follow the
[Filesystem recipe](../guides/editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
in a fresh terminal. Use its **model-free replay** option. The recipe creates
a separate directory and policy, so keep the sample trace files where they are.

Look for two successful directory listings with a denied write between them.
The replay also asks to list the parent directory. Assay allows the tool call,
but the Filesystem server refuses that path. The four decisions are in
`decisions.ndjson` next to `files-mcp.json` in the trial directory.

Keep that terminal open in `files/`. [Verify the four decisions offline](../guides/verify-mcp-decisions-offline.md)
by copying just the package to an empty directory. Try a damaged copy too.
You won't need the server or an AI account for verification.

For Windows, use the [tested release archive route](../reference/product-support.md#published-release-golden-path-published-release-golden-path)
with its bundled fixture server.

## Import from MCP Inspector

If you already have an MCP Inspector session saved as `session.json` and an `eval.yaml` configured for that trace:

```bash
mkdir -p traces
assay import --format inspector session.json --out-trace traces/session.jsonl
assay validate --config eval.yaml --trace-file traces/session.jsonl
```

## Add to CI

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

## Next Steps

- [Write a Policy](../mcp/quickstart.md#step-2-write-a-policy)
- [CI Integration Guide](../guides/github-action.md)
- [Evidence and Compliance](../guides/evidence-store-aws-s3.md)
