# Mem0 Add Memories evidence

This offline example maps a synthetic mutation result to one Assay-shaped
placeholder event. It accepts a frozen sample wrapper or, with explicit
conversion, a synchronous Mem0 OSS Python result. It never connects to Mem0.

**Use synthetic inputs only.** Both modes require `--confirm-synthetic`.
By passing it you declare that the input, filenames and identifiers contain
no personal data or secrets. The mapper copies memory text into the output.
The two false privacy flags reflect your declaration. There is no scanner or
redaction step. Use a disposable output path and keep real memory records out
of this example.

## Try the OSS projection

From the repository root, run

```bash
python3 examples/mem0-add-memories-evidence/map_to_assay.py \
  examples/mem0-add-memories-evidence/fixtures/oss-add.json \
  --confirm-synthetic --from-oss --observed-at 2026-04-13T12:00:00Z \
  --import-time 2026-04-13T12:10:00Z --output /tmp/assay-mem0-oss.ndjson
```

The [synchronous Python source](https://github.com/mem0ai/mem0/blob/50d6f4435b39a94fcc410fc25b45e237849d3bc5/mem0/memory/main.py#L855-L916)
at this revision returns a flat `id`, `event` and `memory` per ADD. See also
[extracted records](https://github.com/mem0ai/mem0/blob/50d6f4435b39a94fcc410fc25b45e237849d3bc5/mem0/memory/main.py#L1209-L1212)
and [procedural memory](https://github.com/mem0ai/mem0/blob/50d6f4435b39a94fcc410fc25b45e237849d3bc5/mem0/memory/main.py#L2048).
This is a shape reference for a synthetic example. Compatibility with other
versions, the hosted API and asynchronous calls is untested.

- Supply only `results` at the top level. Each row needs a string ID, the
  literal `ADD` and a string memory. Optional `role` (string) and `actor_id`
  (string or null) are discarded. Unknown fields cause rejection.
- The projection preserves order, trims ID and memory, and moves `memory`
  to `data.observed.results[i].data.memory`. The wrapper schema,
  `output_format: v1.1` and operation are sample conventions.
- `--observed-at` supplies the caller's observation time with a timezone.
  It becomes `data.observed.timestamp` in UTC. The event time is the
  separate import time. No server timestamp is inferred.
- `data.oss_source.sha256` hashes every original byte, including whitespace
  and dropped fields. `shape_reference` identifies the source inspected,
  without attesting which code produced the input. `assaycontenthash`
  covers the normalized event data (including that digest) and fixed
  specversion, type and content type. Neither hash authenticates the source.
  Keep the original file if you need to verify the projection.

## What one result can establish

The caller received a reported ADD. [Partial storage success](https://github.com/mem0ai/mem0/blob/50d6f4435b39a94fcc410fc25b45e237849d3bc5/mem0/memory/main.py#L1046-L1076)
can yield a subset. The list alone cannot establish the expected count,
complete execution, durable storage, subsequent retrieval or semantic
correctness. [No extracted memories](https://github.com/mem0ai/mem0/blob/50d6f4435b39a94fcc410fc25b45e237849d3bc5/mem0/memory/main.py#L984-L991)
can produce an empty list. This sample declines to map it. An empty list
alone gives no reason for the absence.

Both modes limit UTF-8 input to 262144 bytes, four container levels and
1–100 results. IDs are unique after trimming and limited to 80 characters.
Memory is limited to 280 characters after trimming. Both must be nonempty.
The mapper rejects duplicate JSON keys. These are sample bounds.

## Frozen wrapper

The original wrapper requires `data.memory` inside each result. It accepts
`ADD`, `UPDATE` and `DELETE`. The fixture named `failure` is a valid
synthetic UPDATE, not a failed import or evidence of an OSS ADD path
returning UPDATE. Existing commands need the new confirmation flag.
Fixed import times below preserve the original fixture bytes.

## Map the checked-in valid artifact

```bash
python3 examples/mem0-add-memories-evidence/map_to_assay.py \
  examples/mem0-add-memories-evidence/fixtures/valid.mem0.json \
  --confirm-synthetic --output examples/mem0-add-memories-evidence/fixtures/valid.assay.ndjson \
  --import-time 2026-04-13T12:10:00Z \
  --overwrite
```

## Map the checked-in failure artifact

```bash
python3 examples/mem0-add-memories-evidence/map_to_assay.py \
  examples/mem0-add-memories-evidence/fixtures/failure.mem0.json \
  --confirm-synthetic --output examples/mem0-add-memories-evidence/fixtures/failure.assay.ndjson \
  --import-time 2026-04-13T12:15:00Z \
  --overwrite
```

## Check the malformed case

```bash
python3 examples/mem0-add-memories-evidence/map_to_assay.py \
  examples/mem0-add-memories-evidence/fixtures/malformed.mem0.json \
  --confirm-synthetic --output /tmp/mem0-malformed.assay.ndjson \
  --import-time 2026-04-13T12:20:00Z \
  --overwrite
```

This third command is expected to fail because the malformed fixture violates
the bounded mutation-result shape.

## Important boundary

This mapper writes sample-only placeholder envelopes.

It does not:

- register a new Assay Evidence Contract event type
- treat Mem0 memory semantics or mutation semantics as Assay truth
- imply that Assay independently verified memory correctness or profile truth
- claim that this sample already defines a stable upstream wire-format contract

This sample targets the smallest honest Mem0 mutation-result surface, not a
search export, retrieval truth, graph export, or profile truth surface.

We are not asking Assay to inherit Mem0 memory semantics, retrieval semantics,
or user-profile semantics as truth.

For the checked-in fixture corpus, the mapper also stays inside the same
small, deterministic JSON profile used by the other interop samples. It is
honest about deterministic hashing for this sample corpus without pretending to
be a full RFC 8785 canonicalizer for arbitrary JSON input.

## Checked-in fixtures

- `fixtures/oss-add.json`: synthetic synchronous OSS ADD with role and null actor ID
- `fixtures/valid.mem0.json`: bounded mutation-result artifact with one `ADD`
  event
- `fixtures/failure.mem0.json`: bounded mutation-result artifact with one
  `UPDATE` event
- `fixtures/malformed.mem0.json`: malformed import case
- `fixtures/valid.assay.ndjson`: mapped placeholder output with fixed import time
- `fixtures/failure.assay.ndjson`: mapped placeholder output with fixed import time


## Offline tests

```bash
python3 -B -m unittest discover -s examples/mem0-add-memories-evidence
```
