# Traces and Evidence

A trace records inputs and responses for replay. An evidence bundle packages
retained events for verification. The two formats serve different purposes.

## Traces

A trace can include tool names, arguments, results and ordering. Replay lets
you evaluate recorded responses without asking a model to generate them again.
A trace alone cannot establish that every call was captured. Live evaluators
may still use the network.

[Compare two file writes in the playground](https://getassay.dev/playground/?example=scope-note).
Switch from `note.txt` to `new.txt` and watch the decision change. These are
precomputed policy checks. To inspect evidence from a real run,
[verify an MCP decision log offline](../guides/verify-mcp-decisions-offline.md).

## Evidence Bundles

A bundle contains a manifest and CloudEvents records. The following commands
assume you already have a profile. For a self-contained example, see
[Verify a sample bundle](../index.md#verify-a-sample-bundle).

```bash
# Create bundle
assay evidence export --profile assay-profile.yaml --out bundle.tar.gz

# Verify integrity
assay evidence verify bundle.tar.gz

# Lint for issues
assay evidence lint bundle.tar.gz --format sarif

# Lint with compliance pack; --fail-on warn also gates the pack's warning-level checks
assay evidence lint --pack eu-ai-act-baseline --fail-on warn bundle.tar.gz

# Compare bundles
assay evidence diff baseline.tar.gz current.tar.gz
```

For sandboxed runs, `assay sandbox --profile out.yaml` also writes a sibling
evidence profile sidecar such as `out.evidence.yaml`. That sidecar is the
machine-readable input for `assay evidence export` when you want bundle evidence
from the sandbox profiling flow, including supported
`assay.sandbox.degraded` events.

### Bundle ID

In the [v1 contract](../spec/EVIDENCE-CONTRACT-v1.md), `bundle_id` carries
the same digest as `run_root`. It binds the ordered event content hashes.
It is not a checksum of the compressed file. For example, changing the
manifest producer does not change this ID. Verify an independently trusted
archive digest when you need an exact byte match.

### Comparing Bundles

`assay evidence diff` verifies both bundles, then compares the retained verified events
on three layers:

- **Retained events by content id.** Every event carries a verified `content_hash` over its
  type, subject and payload; `run_root` binds the ordered sequence of those hashes. The report
  prints both `run_root`s and lists events present on one side only, named by content id, type
  and sequence number. Unequal roots are a sound witness that the retained events differ;
  equal roots that they do not.
- **Subject projections.** Added and removed `.net`, `.fs` and `.process` subjects (hosts,
  paths, process names), as before.
- **Outside `run_root`.** Values the content hash does not bind (the manifest producer, unknown
  manifest keys, and per content id the event's source, producer, privacy flags and digest
  sidecars), compared by value and not authenticated; `outside_run_root.differing` in JSON.

Before that line it names the values outside `run_root` that differ, or says none of the
compared ones does; run identity and time are not compared. The output ends with one of these
lines:

```
No differences in retained verified events by content id: run_root equal.
Retained verified events differ: run_root differs; 1 added, 1 removed by content id.
Retained verified events differ: run_root differs; no content id added or removed (order or multiplicity differs).
```

Equal projections with a differing `run_root` are reported as differing, never as clean.
Absence and completeness are not established: the comparison covers what both bundles
retained, not what happened. Exit code is `0` whenever both bundles verify and the comparison
completes, with or without differences; a bundle that fails to open or verify is an error.
`--format json` carries the same data under `retained_events` (`run_root_equal`, `added`,
`removed`) and `outside_run_root` (`differing`), next to the existing subject sets.

### BYOS Storage

Push bundles to your own S3-compatible storage:

```bash
assay evidence push bundle.tar.gz --store s3://bucket/evidence
assay evidence pull --bundle-id sha256:abc... --store s3://bucket/evidence
assay evidence list --store s3://bucket/evidence
```

Supported: AWS S3, Backblaze B2, Cloudflare R2, MinIO, Azure Blob, GCS.

---

## Trace Format

Assay uses line-delimited JSON (`.jsonl`). One agent run is an episode: an `episode_start`, the
`tool_call` and `step` events in between, and an `episode_end`.

```jsonl
{"type":"episode_start","episode_id":"e1","timestamp":1766829600000,"input":{"prompt":"Change Alice's email"}}
{"type":"tool_call","episode_id":"e1","step_id":"s1","timestamp":1766829600100,"tool_name":"get_customer","call_index":0,"args":{"id":"cust_123"},"result":{"name":"Alice","email":"alice@example.com"}}
{"type":"tool_call","episode_id":"e1","step_id":"s2","timestamp":1766829600200,"tool_name":"update_customer","call_index":0,"args":{"id":"cust_123","email":"alice@newdomain.com"},"result":{"success":true}}
{"type":"episode_end","episode_id":"e1","timestamp":1766829600300,"outcome":"pass","final_output":"Updated Alice's email."}
```

| Event | Required fields | Notes |
|-------|-----------------|-------|
| `episode_start` | `episode_id`, `timestamp` | `input.prompt` is the prompt a test is matched on |
| `tool_call` | `episode_id`, `step_id`, `timestamp`, `tool_name` | `args`, `result` and `error` are optional; the episode must be open |
| `step` | `episode_id`, `step_id`, `timestamp`, `kind` | Model or tool steps; optional `name`, `content` and `meta` |
| `episode_end` | `episode_id`, `timestamp` | `final_output` is the replayed response |

`timestamp` is an integer number of milliseconds, for example `int(time.time() * 1000)` in Python.
Evaluation stops with exit code 2 and names the line when an event has another `type`, a field
of the wrong type or a missing required field, when a `tool_call` names an episode that is not
open, or when an `episode_start` reopens an episode that is still open. Two episodes with the
same prompt are refused too, including one that is still open at the end of the file. A row
without a `type` is an older replay row: convert it with `assay trace migrate`.

---

## Creating Traces

### From MCP Inspector

Export your session from [MCP Inspector](https://github.com/modelcontextprotocol/inspector), then import:

```bash
assay import --format inspector session.json --out-trace traces/session.jsonl
```

This creates:
- `traces/session.jsonl` — The normalized trace

If you use `--init`, the current implementation still scaffolds legacy `mcp-eval.yaml`.

### From Other Formats

```bash
# Raw JSON-RPC messages
assay import --format jsonrpc messages.json
```

### Manual Creation

Copy the complete [JSONL example](#trace-format) into `traces/test.jsonl`,
one object per line. A bare tool name and result omit the episode and step
identifiers. To generate a matching config and trace together, use the
[Quick Start](../getting-started/quickstart.md).

## Trace Storage

Choose the trace path with `--out-trace` on import and `--trace-file` for replay.
The [SQLite cache](cache.md) defaults to `.eval/eval.db`. Keep credentials
and private arguments out of any fixtures you commit.

## Trace Fingerprinting

The replay cache and `--incremental` use the parsed trace identity. This
includes the response text, model and metadata, including ordered tool calls.
A whitespace-only edit to JSON need not change that identity.

## Working with Traces

### Inspect a Trace

```bash
# Count recorded tool calls by name in a native event trace (requires jq)
jq -r 'select(.type == "tool_call") | .tool_name' traces/test.jsonl | sort | uniq -c
```

### Validate a Trace

```bash
# Check every configured prompt appears verbatim in the trace
assay trace verify --trace traces/golden.jsonl --config eval.yaml

# Output:
# truncation ordinal=1 kind=episode_start episode_id="ep-1" pointer=/input reading=unmeasured
# truncation ordinal=1 kind=episode_start episode_id="ep-1" pointer=/meta reading=unmeasured
# truncation ordinal=2 kind=step episode_id="ep-1" step_id="s1" pointer=/content reading=unmeasured
# ...
# ✅ Trace Verification Passed: All 3 config tests found in trace.
```

Before the coverage verdict, `trace verify` prints one truncation reading per event
occurrence and per field the ingest stage scans (`/input` and `/meta` for an episode start,
`/content` and `/meta` for a step, `/args` and `/result` for a tool call; an episode end
scans nothing and is printed with `fields=none`). The ordinal counts yielded events, so a
V1 record expands to three ordinals; it is a locator, not a JSONL line number or a proof
of origin. Identifiers and stage names are printed as JSON string literals escaped to
printable ASCII.

Readings come from the ADR-050 observation carrier and mean exactly this:

- `lossy`: a loss record covers the field. Truncation happened at some stage and the
  original bytes are not in the trace.
- `measured_clean stage="<name>" ceiling=<bytes>`: the named stage reports it did not
  shorten anything under this field at that ceiling. This is stage-local, not end-to-end
  completeness; an exporter or host upstream may already have cut the value.
- `unmeasured`: no trusted stage reports on the field. Absence of a record is not
  intactness. A value that still carries the in-band `...[TRUNCATED]` mark with no loss
  record also reads `unmeasured`, never clean.

No stage is trusted by default, so a fresh run shows `lossy` or `unmeasured` only. Pass
`--trust-stage <name>` once per stage whose clean report you accept; the ingest stage is
`assay.trace.upgrader`, and trusting it is trusting this local scan, not the original
producer. Trust never turns `lossy` into anything else. The readings are informational: the
exit code is still decided by prompt coverage alone.

When a configured prompt is absent verbatim but its stage-local truncated shape is present
in the trace, the failure report keeps that verdict and cites one line per `EpisodeStart`
occurrence of the retained prompt, each with that occurrence's `/input` reading:

```text
❌ Trace Verification Failed (1 unresolved test):
  • 1 test matches stage-local truncation shape (exact prompt coverage cannot be established):
     - test-0
       ordinal=1 /input reading=lossy
       ordinal=2 /input reading=unmeasured
```

```bash
assay trace verify --trace traces/golden.jsonl --config eval.yaml \
  --trust-stage assay.trace.upgrader
```

If the trace cannot be read to the end, the rows already printed are followed by
`truncation incomplete after_ordinal=<n> error="..."` and the command fails; those rows
describe only the events before the failure.

### Compare Traces

```bash
# Diff two traces
diff -u traces/v1.jsonl traces/v2.jsonl
```

This shows line differences, including formatting. It does not summarize tool semantics.

## Trace Best Practices

### 1. Use Descriptive Names

```
traces/
├── golden-customer-flow.jsonl      # ✅ Clear purpose
├── edge-case-empty-cart.jsonl      # ✅ Specific scenario
└── test1.jsonl                     # ❌ Unclear
```

### 2. Version Your Traces

When agent behavior changes intentionally, create new traces:

```bash
# Old baseline
traces/v1-customer-flow.jsonl

# New baseline after feature addition
traces/v2-customer-flow.jsonl
```

### 3. Keep Traces Small

Large traces slow down testing. Record only what's needed:

- **Good:** 10-50 tool calls covering critical paths
- **Avoid:** 1000+ calls from a full day's logs

### 4. Commit Golden Traces

Review trace contents for private data and credentials. Only commit fixtures safe to share:

```bash
git add traces/golden.jsonl
git commit -m "Add golden trace for customer workflow"
```

---

## Trace vs. Live Testing

Use recorded inputs and deterministic checks for repeatable regressions.
Use live calls to observe current behavior. Latency, cost and repeatability
depend on the model, evaluator, cache and environment.

## See Also

- [Importing Traces](../mcp/import-formats.md)
- [Replay Engine](replay.md)
- [Cache & Fingerprints](cache.md)
