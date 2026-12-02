# OTel GenAI + OpenInference projection (`assay.otel_projection.v0`)

A read-only, one-directional, lossy view of assay runtime evidence as OpenTelemetry GenAI attributes
plus an OpenInference `span.kind`, so an OTel/OpenInference backend can read assay evidence without
learning assay's vocabulary.

This is a **mapping, not a rewrite**. assay artifacts are the source of truth; the standard fields are
a projection of them. Nothing is parsed back. The output declares this with two top-level fields that
are part of the contract, not decoration:

- `lossy: true` — the standard fields do not carry everything the assay artifacts do.
- `source_of_truth: "assay artifacts"` — the record is the assay artifact, not this view.

Implemented by `assay_core::otel::projection::project`. Golden fixtures (a committed input and its
expected projection) live in `crates/assay-core/tests/fixtures/otel_projection/`, so an external
reader sees the contract concretely and a mapping drift is caught by a test rather than by prose.

## Versioning

```json
"semconv": { "otel_genai": "open-telemetry/semantic-conventions-genai@d0e74ba6c48bcc4ded473b1828a8212f06b23753", "openinference": "pinned" }
```

OTel GenAI semantic conventions are still Development upstream (as are the MCP conventions). The pin
is the tag commit of the dedicated repository's first release, `v0.1.0` (2026-11-21), and every
attribute in that release is Development status. The projection and MCP ingest share one commit pin.
A bump is an explicit change, never a silent reinterpretation. `openinference` is pinned by name (its
span-kind set is stable enough to target).

Assay 8.0 pinned the pre-release commit `434c91dcc34ed038e3048c07720ddfed2c6bddfc`. An
`otel.genai_semconv_version` that names it, as `repo@commit` or as the bare commit, still validates.
It does not select the attribute table: the projection and the ingest use the release pin. The
tracing client's `assay.semconv.genai` span field echoes the configured string, as in 8.0. Every
`gen_ai.*` name Assay emits has the same standing in both revisions' tables: defined in both, or,
like the tracing client's retired `gen_ai.prompt` (written only in `redacted_inline` capture mode),
in neither. The four names `v0.1.0` dropped from the pre-release table (`gen_ai.prompt.variable`,
`gen_ai.token.type`, `gen_ai.usage.cache_creation.input_tokens`, `gen_ai.workflow.name`) are not
among the names Assay emits.

The pin names the GenAI **agent/tool** span surface (`execute_tool`, `gen_ai.provider.name`,
`gen_ai.tool.*`). Pinning a Development-status release names the attribute table Assay wrote
against; it is not a Stable-release compatibility claim.

A future slice may also emit the OTel **MCP** semantic conventions (`mcp.*`) for these spans, since
assay's `mcp_tools` are MCP tool calls; the MCP conventions are Development today, so that is a
deliberate later addition, not part of v0.

## Mapping

| assay input | projected as | honesty qualifier |
| --- | --- | --- |
| `capability_surface.mcp_tools[]` | OTel `execute_tool` span (`gen_ai.operation.name=execute_tool`, `gen_ai.provider.name=assay`, `gen_ai.tool.name`) + OpenInference `span.kind=TOOL` | `assay.claim_class=observed` |
| `capability_surface.policy_decisions[]` (`<verdict>:<key>`) | OpenInference `span.kind=GUARDRAIL` span + `assay.decision` | `assay.claim_class=observed` |
| `enforcement_health.v0` | a **separate** `span.kind=GUARDRAIL` enforcement span with `assay.enforcement.*` | `assay.claim_class=enforcement` |
| `observation_health.v0` | run-level `resource_attributes` (`assay.observation.*`) | (context, not a claim) |
| `capability_surface` raw sets (endpoints, paths, execs) | run-level `resource_attributes` under `assay.*` | the lossy part, stated |
| declared-vs-observed findings (when supplied) | `span.kind=EVALUATOR` or `GUARDRAIL` | *next slice* |

## The load-bearing rule: enforcement is its own span, never on a tool span

Enforcement is projected as a separate span, not as attributes hung next to a tool span. If a tool
span carried `tool ran` and the enforcement attributes together, a downstream tool reads "tool
executed successfully" and misses that the load-bearing claim was "enforcement was active / blocked /
failed". So enforcement gets its own guardrail-style span carrying `assay.claim_class=enforcement` and
the `assay.enforcement.*` attributes, and **no tool span ever carries an `assay.enforcement.*`
attribute**. This is asserted by a test.

Absence of an enforcement span means no `enforcement_health` was supplied. It does **not** mean
enforcement was absent; that distinction lives in the carrier itself
(`network_enforcement: absent | active | failed | not_applicable`).

## Non-claims

The projection carries its own `non_claims`, and they are the point of doing it this way:

- the standard fields are a view, not the source of truth;
- observed is not enforced (tools are `observed`, enforcement is a separate span);
- absence of an enforcement span is not a claim that enforcement was absent;
- the version is pinned and a bump is explicit.

## CLI

`assay project-otel` emits `assay.otel_projection.v0`, a lossy, read-only projection of assay evidence
into selected OTel GenAI / OpenInference-shaped fields. It reads files, parses JSON, calls the library
projector, and writes JSON — it is transport only, with no projection logic of its own.

```bash
assay project-otel \
  --capability-surface capability-surface.json \
  --observation-health observation-health.json \
  --enforcement-health enforcement-health.json
# or write to a file (stdout stays empty on success):
assay project-otel --capability-surface capability-surface.json --out projection.json
```

Only `--capability-surface` is required; `--observation-health` and `--enforcement-health` are
optional and follow the library signature (an absent enforcement-health makes no enforcement claim).
On a read or parse error the command writes a message to stderr and exits non-zero (`2`) with an empty
stdout, and never echoes raw artifact content. It is not a telemetry pipeline: it produces a
projection JSON document, it does not export OTLP, open a network connection, or emit runtime proof.

### Source-file preservation (v6.22.0)

`project-otel --out` and `assay-mcp-server enforcement-sarif --output` refuse a file
output that aliases a named input, including through a hardlink or symlink. They keep
input files open and compare the output handle before truncation or writing. Existing,
distinct output files can still be overwritten. `enforcement-sarif` also protects
file-backed stdin when `--input -` is combined with `--output PATH`. Projection content
and stdout behavior are unchanged. This protection does not cover output written to
stdout, shell output redirection, or writes by other processes; it does not make output
publication atomic.

## Scope

This is the projection function, its fixtures, and the read-only `assay project-otel` CLI wrapper.
There is no OTLP exporter and no live telemetry path yet; those are later slices, kept separate so the
contract and its fixtures stand on their own first.

## Tool-decision-truth projection (`assay.tool_decision_truth.otel_projection.v0`, experimental)

A second, experimental projection turns VERIFIED tool-decision-truth recipe rows into the same OTel
GenAI + OpenInference view. It runs over an evidence bundle, not loose carriers:

```bash
assay project-otel --evidence-bundle tdt.tar.gz
```

The bundle is verified first — `verify-tool-decision-truth` pairs each recipe row with the carrier it
cites by content digest and runs the fail-closed check — and **the projection is only produced if every
row verifies**. On a failed verification nothing is serialized or written, not even to `--out`: this is
a view over verified evidence, never a best-effort trace extractor. `--evidence-bundle` is mutually
exclusive with the capability-surface inputs: `--capability-surface`, `--observation-health`, and
`--enforcement-health`.

Each verified decision becomes one `TOOL` span (`gen_ai.operation.name=execute_tool`, `gen_ai.tool.name`,
`openinference.span.kind=TOOL`). The verdict and the digests ride in `assay.tdt.*`
(`decision_verdict`, `run_verdict`, `observed_input_digest`, `declared_policy_digest`,
`decision_identity_digest`, `carrier_content_digest`, `source_class`, `source_class_basis`), and
`assay.claim_class="derived"`
marks the span as a derived comparison over observed and declared data — not a raw observation (unlike
the capability-surface tool spans) and not enforcement. **No raw arguments and no `args_digest` are
projected**; the view carries only the higher-level identity and content digests. The same `lossy:true`
/ `source_of_truth` / pinned-semconv discipline applies. Golden fixture:
`crates/assay-core/tests/fixtures/tdt_otel_projection/`.

`source_class` is copied from the carrier, which asserts it about itself. Verification checks that a
row coheres with its carrier and does not establish the source class, so the span also carries
`assay.tdt.source_class_basis="asserted"`, the same `asserted` / `checked` basis vocabulary the seal uses.
