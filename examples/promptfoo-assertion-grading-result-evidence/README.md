# Verify Promptfoo results with Assay

Can a verified bundle contain a failed test? **Yes.** This example imports two
`equals` assertions. One passed and one failed. Verification checks the
integrity of the bundle, independently of those outcomes.

## Try it offline

With the [Assay CLI](../../docs/getting-started/installation.md) on your PATH,
run these commands from this directory in a POSIX shell. The sample uses
[results.jsonl](results.jsonl) and needs no Node.js, Python, model or API key.

```sh
out=$(mktemp -d)
assay evidence import promptfoo-jsonl \
  --input results.jsonl \
  --source-artifact-ref results.jsonl \
  --bundle-out "$out/receipts.tar.gz"
assay evidence verify "$out/receipts.tar.gz"
assay evidence show "$out/receipts.tar.gz" --format json
```

Look for `Bundle verified` and two events. In each event, read `data.result`.

| Event | pass | score | reason |
| --- | --- | --- | --- |
| First | true | 1 | Assertion passed |
| Second | false | 0 | Omitted because the original message contains the compared text |

For this sample, both events report the SHA-256 of `results.jsonl` in
`source_artifact_digest`. Neither event contains the compared text.

When using your own data, keep the input unchanged during import. Assay reads
it once to compute the digest and again to extract the results. Review the
receipts before sharing, especially passing reasons and source references.

## What can a reviewer establish?

In the same shell, generate a summary of the evidence in the bundle.

```sh
assay trust-basis generate "$out/receipts.tar.gz" --out "$out/trust.json"
cat "$out/trust.json"
```

Find `external_eval_receipt_boundary_visible` with level `verified`.
This shows that Assay recognized the evaluation receipts. It says nothing
about whether the model was correct or the entire evaluation passed.

## Sample provenance

The two lines in `results.jsonl` are compact JSON serializations of the
[passing](discovery/valid.full-jsonl-row.json) and
[failing](discovery/failure.full-jsonl-row.json) rows captured with
Promptfoo 0.119.0 on 2026-04-24. The [capture notes](discovery/FIELD_PRESENCE.md)
and [historical fixtures](fixtures/) preserve the original experiment.
The placeholder envelopes in that directory are separate from the CLI receipts.

For your own data, check the [supported JSONL input](../../docs/reference/cli/evidence.md#promptfoo-jsonl-import).
The importer accepts binary-scored `equals` components under
`gradingResult.componentResults`.
