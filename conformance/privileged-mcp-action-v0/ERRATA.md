# Errata for privileged-mcp-action/v0

**Applies to corpus digest `sha256:37f6b8689799543de97e89449090492e7f068a75ebcf8bb7c341b25403895ba5`
(`candidate.5`, sixteen vectors) AND to the implementation that digest was measured against.** Two
conditions void it, not one.

An earlier version of this line said "and to nothing else. If the digest changes, this file is void",
which is false in the direction that makes the document look more durable than it is. Every number
below is produced by deleting a rule *from an implementation* and seeing whether the corpus notices.
The implementation can move while the digest does not, because the digest covers vector bytes only.
Pinning to the digest alone would leave exactly the silent staleness this errata exists to describe,
one level up and in the file describing it.

So: void when the digest changes, and void when a declared implementation source changes without a
re-measurement. The second is not left to good intentions — `conformance/adequacy/results.json` is
re-derived by [`adequacy-drift.yml`](../../.github/workflows/adequacy-drift.yml) and the numbers here
are checked against it, so the two coming apart is a red check rather than a quiet disagreement.

Recorded 2026-08-19 against `candidate.4`, and re-derived 2026-12-01 when the digest moved to
`candidate.5`. **No vector, expectation or digest is changed by this file.** A published corpus whose
digest is its identity does not get edited; it gets an erratum, and a later corpus gets the fix.
`candidate.5` is that later corpus for two of the rules this file listed as undiscriminated. What this
file said about `candidate.4` is kept below as that corpus's record.

## The `candidate.4` record, unchanged

For corpus digest `sha256:cb58ce91863f52e0568742b977f0642158453ec11bbcd25821f9171dccd03342`
(`candidate.3` and `candidate.4`, fourteen vectors) this file said, and it still holds for that
digest: reproducing all fourteen outcomes can distinguish an implementation on **at most five** of
thirty declared in-scope rules, five of thirty or 16.7%. Twenty-five could not be distinguished,
including the `origin` and `code` legs of the Stage 3 marker triple, which the adequacy manifest
recorded as known holes against that digest. A 14 of 14 reproduction against `candidate.3` or
`candidate.4`, such as the one reported on [#1840](https://github.com/Rul1an/assay/issues/1840),
stays valid for that digest and claims at most those five.

`candidate.5` adds two vectors, contributed on #1840 by @hippoley, which close those two legs. The
fourteen earlier bundles are byte-identical. Everything after this section is about `candidate.5`.

## Historical v0 run-schema identity

The first four published candidate tags declared the same canonical schema identity even though that
identity resolved to two different schema resources. The declared `$id` was:

`https://raw.githubusercontent.com/Rul1an/assay/privileged-mcp-action-v0-candidate.1/conformance/privileged-mcp-action-v0/report.schema.json`

| candidate tag | cases | `report.schema.json` SHA-256 |
|---|---:|---|
| `candidate.1` | 13 | `ebbee1990a7206cfe5ea7c23f54079f6eeb0b263cf750fb57a77b50b0f72aa9b` |
| `candidate.2` | 13 | `ebbee1990a7206cfe5ea7c23f54079f6eeb0b263cf750fb57a77b50b0f72aa9b` |
| `candidate.3` | 14 | `571e35aed92ae0c23f78c81021cb1c604f307f1e9dd4700a6aedc884d6be0d16` |
| `candidate.4` | 14 | `571e35aed92ae0c23f78c81021cb1c604f307f1e9dd4700a6aedc884d6be0d16` |
| `candidate.5` | 16 | `f3187d67145d7152b19c29803065fbc9129465de2553db20ca41b113b45c59c2` |

Interpret a historical v0 run record with the schema and validator from its exact candidate tag;
do not dereference the `candidate.1` `$id` and assume those bytes describe a `candidate.3` or
`candidate.4` record. Candidate tags and their assets remain immutable. The portable successor is
[`urn:assay:schema:privileged-mcp-action:conformance-run:v1`](report.v1.schema.json). This mapping
documents the collision; it does not retroactively repair the identity of any v0 schema resource or
run record.

v1 fixed the case count at fourteen. No candidate tag carries it, and it is kept byte-identical in
`report.v1.schema.json` because a fourteen-case v1 record is published in `conformance/public-runs/`
and the current validator still accepts it. `candidate.5` is bound to sixteen vectors and is the first
candidate whose run-record schema declares its own identity,
[`urn:assay:schema:privileged-mcp-action:conformance-run:v2`](report.schema.json). A v2 record takes
its case count from the corpus digest it names. Growing a corpus therefore adds a row to that table and
does not change a resource under an existing identity, which is what happened between `candidate.2`
and `candidate.3`. The `candidate.5` row states the bytes that tag will be cut from; it is a binding
until the tag exists.

## What reproducing this corpus can and cannot distinguish

Reproducing all sixteen outcomes **can distinguish an implementation on at most seven of the
profile's rules, and even those only at the points these vectors probe.** It cannot distinguish it on
the other twenty-three, and it does not demonstrate agreement on the profile.

The ceiling wording is load-bearing. Mutation adequacy licenses one direction only: *a surviving
mutant means the corpus cannot transmit that rule.* It does **not** license the reverse, that a killed
mutant means anyone reproducing the outcomes holds the rule. A kill shows that deleting the rule from
*this* implementation moved an outcome, which is a fact about this implementation. Seven is a bound on
what can be shown here, never a floor on what was shown.

This is not a defect in the vectors as written, nor a claim that the reference implementation is
wrong. It is a statement about **what sixteen vectors can transmit**. Where the profile promises a
rule that no vector isolates, an implementation can omit that rule, reproduce all sixteen expected
outcomes, and be indistinguishable here from one that honours it.

## The measurement

Thirty declared in-scope rules, each promised by [v0.md](../../docs/profiles/privileged-mcp-action/v0.md)
with a quoted sentence and section reference (audited independently; none is an implementation
detail smuggled into the count).

```
8 of 30 DECLARED in-scope rules killed (26.7%). 4 declared out of scope, 34 rules declared.
control-killed. 20 mutant(s) survived. 0 KNOWN HOLES.
```

That block is the tool's own output, kept verbatim. Its denominator is now this document's
denominator too, **thirty**: with no acknowledged hole left against this digest, the tool's scored
rules and the rules this document is about are the same set. For `candidate.4` they were not, because
the two known holes sat outside the tool's denominator of 28 while failing to transmit exactly as a
survivor does.

Its numerator of 8 is still not the number to quote here. It counts rules the corpus discriminates
*against this implementation*. One of the eight does not survive the change of subject to a third
party (below), so the numerator here is **seven**.

**Seven of thirty, 23.3%.**

Reproduce the tool's run with [`corpus-adequacy`](https://github.com/corpus-adequacy/corpus-adequacy)
at commit `13048989c84ab6b4e0281f9514ea45fb79a2d8b4`, from the repository root, with that tool checked
out as a sibling directory:

```
python3 ../corpus-adequacy/corpus_adequacy.py \
  conformance/adequacy/privileged-mcp-action-v0.manifest.json
```

At that commit the process runner measures a disposable copy of the repository in the system temp
directory and does not write your checkout; its lock file lives in temp too. The copy leaves out
only `.git`, and it is refused above 64 MiB or 10,000 entries, so a build directory such as `target/`
in the checkout makes the run stop with `materialization exceeds the ceiling of 67108864 bytes`
before anything is measured or written. Move it out of the tree first. The copy is not an atomic
snapshot, so do not edit the tree while it is being taken.

An earlier version of this paragraph said the tool edits declared source files in place and restores
them. That described the runner before corpus-adequacy isolated process and batch runs from the
checkout (corpus-adequacy #20, 2026-08-20), not the pinned commit.

## The seven rules a reproduction can distinguish

| rule | isolated by | what the vector actually probes |
|---|---|---|
| exactly one decision record | `bad-103` | two well-formed decisions |
| an unrecognised in-namespace payload schema fails closed (Stage 2) | `bad-104` | a `.v1` decision payload beside a `.v0` decision. **It isolates the rejecting arm only.** An implementation that selects decisions by family still rejects `bad-104`, on decision cardinality instead, and no vector carries a non-`.v0` observation or establish payload, so exact-schema selection is isolated in no family (rules 21 to 23 below) |
| the decision `action.target_digest` is a well-formed sha256 | `bad-102` | **`null` only.** No vector carries uppercase hex, a wrong length, an empty string, or a missing `sha256:` prefix, all of which §5 Stage 2 also names |
| `fail_closed` equals (`decision` == `"deny"`) | `bad-106` | **the deny arm only.** No vector carries `allow` with `fail_closed: true`, so an implementation checking only `deny ⇒ fail_closed` reproduces all sixteen |
| a marker binds on the `target_digest` leg | `bad-105` | an all-zero digest, tool name matching |
| `caller_visible_error.origin` must be `"assay-proxy"` (Stage 3 triple) | `ok-006` | a deny decision and a bound denial observation whose payloads equal `ok-001`'s except for `origin: "other-proxy"`. The observation is valid and inert, so `caller_visible_denial` is `incomplete` where `ok-001`'s is `confirmed`. With the leg deleted, the reference reports `confirmed` for `ok-006` and for no other vector |
| `caller_visible_error.code` must be `-32042` (Stage 3 triple) | `ok-007` | the same with `code: -32041`. The response digest changes with the code, and §5 Stage 2 asks only that it be a well-formed sha256, so the code is the one member the profile reads that differs from `ok-001`. With the leg deleted, the reference reports `confirmed` for `ok-007` and for no other vector |

The last two rows are minimal pairs against `ok-001`, checked on the bundle payloads rather than read
off the generator, and the per-vector movement was measured by applying each mutant on its own at the
commit that carries the vectors. An implementation that reproduces `ok-001` and `ok-006` must look at
`origin`, and one that reproduces `ok-001` and `ok-007` must look at `code`, which is why both count
for a third party and not only against the reference.

### The eighth is not isolated for a third party

The tool kills the **closed decision vocabulary** rule, and for the reference implementation that is
correct. It does not carry over. `bad-107`'s decision payload is `{"decision": "permit", …,
"fail_closed": true}`, and `"permit"` is not `"deny"`, so §5 Stage 2's `fail_closed` rule is
independently violated by the same record. A stranger who applies the `fail_closed` rule without
guarding it on vocabulary membership rejects `bad-107` on that ground alone and never implements the
closed set.

The reference implementation does guard it — `verify_privileged_mcp_action.rs:560` only compares
`fail_closed` when `DECISION_VOCAB.contains(&d)` — and that guard is an implementation choice the
profile nowhere requires. Secondary point on the same row: with the vocabulary check deleted, the
reference reaches `unreachable!("decision vocabulary is closed")`, so the mutant is killed by a panic
rather than by a verdict, and reproducing a crash is not what this corpus asks anyone to do.

The rule is therefore counted below among the twenty-three, not among the seven.

## The twenty-three it cannot

Each is promised by [v0.md](../../docs/profiles/privileged-mcp-action/v0.md). Numbered so the count is
checkable against the list. `candidate.4`'s list had twenty-five; the two Stage 3 marker legs it
numbered 21 and 22 are now in the table above, and the exact-schema rules that followed them are
renumbered 21 to 23.

**Cardinality and record shape**
1. at most one observation record
2. at most one establish record
3. the observation `caller_visible_response_digest` is a well-formed sha256
4. the decision `tool.name` is a non-empty string
5. the observation `call.tool_name` is a non-empty string
6. the event type equals the payload schema it declares — *structurally blocked, see below*
7. an in-namespace event type over a payload declaring no in-namespace schema fails closed — *structurally blocked, see below*

**Closed vocabularies**
8. the decision value is in the closed set `allow | deny` — *see the section above; the tool scores this killed*
9. the decision `reason` is in the closed producer set
10. the decision `drift_state` is in the closed set
11. the `establish_path` is in the closed set
12. `establish_attempted` equals (`run_outcome` != `not_performed`)

**Marker binding**
13. a marker binds on the `tool_name` leg
14. a caller-visible denial marker is backed by a decision record — *no vector can ever isolate this, see below*
15. a marker with a null or empty `call.target_digest` is unbindable and invalid

**Marker payload members**
16. `caller_visible_error.code` is present and non-null
17. `caller_visible_error.origin` is present and non-null
18. `caller_visible_error.reason` is present and non-null

**Producer non-claims**
19. the decision carries the five producer non-claims verbatim — *not derivable from the spec text, see below*
20. the observation carries the four producer non-claims verbatim — *not derivable from the spec text, see below*

**Exact-schema selection (Stage 2)**
21. an observation is selected only on the exact `.v0` schema; any other `assay.denied_call_observation.`
    schema is an unrecognised profile schema, invalid
22. the same for a decision (`assay.enforcement_decision.`)
23. the same for an establish record (`assay.manifest_establish.`)

Rules 16 and 17 are not closed by `ok-006` and `ok-007`. Those two vectors carry a present, wrong
value; rules 16 and 17 are about a missing or null member, which no vector carries.

The triple's third leg, `schema`, cannot decide anything on this path: only a payload whose schema is
exactly `assay.denied_call_observation.v0` is selected as an observation, so the classifier never sees
another schema. An earlier version of this sentence said the leg is decided earlier at Stage 2. The
stage was right and the part was not named: what forecloses the leg is exact-schema selection
(rule 21), not the arm that rejects `bad-104`. That arm only rejects; it never admits a payload as an
observation, so deleting it leaves the leg exactly as unreachable. Rule 21 is itself undiscriminated:
with observation selection relaxed to the family, all sixteen outcomes still reproduce. On
`candidate.4`'s fourteen vectors, deleting the schema leg as well made the verifier report
`caller_visible_denial` confirmed for a bundle equal to `ok-001` except for a `.v1` observation schema,
which the unmodified verifier rejects as invalid, and still all fourteen reproduced. `candidate.4`
isolated none of the triple's three legs. `candidate.5` isolates two, `origin` and `code`; the third
stays moot, and the rule that makes it moot is still not isolated.

## Which of the twenty-three a new vector could close, and which it could not

An earlier draft of this file had this exactly backwards, and the correction matters because it
changes what a fix costs.

**Ordinary, closable by writing a vector** — including 21 to 23, which need a new vector entry and no
change to the builder functions: `event()` takes the type from the payload schema, so a `.v1`
observation, decision or establish payload yields a well-formed bundle. For 22 the `.v1` decision has
to stand alone, since beside a `.v0` decision it is rejected on cardinality either way.

`candidate.5` is the worked example. This section used to name the two marker legs as ordinary too:
the generator hard-coded the marker shape in `observation_record()`, but a vector varying `code` or
`origin` needed no structural change. The contributed patch made `observation_record()` take both as
parameters, built the committed response body from the same `code`, and added `ok-006` and `ok-007`.
The price was the ordinary one, a new digest.

**Structurally blocked, needing a generator change rather than a vector** — rules 6 and 7. `event()`
sets `"type": payload["schema"]` unconditionally at lines 124 and 131, so no vector this generator can
emit has a type/schema mismatch, and a payload with no `schema` member raises `KeyError` before a
bundle exists.

**Not closable by any vector at all** — rule 14. `marker_not_backed` fires only when there is no
decision record, and a bundle with no decision record already violates the decision-cardinality rule
unconditionally. On the declared comparison surface no bundle can exist in which this rule alone moves
an outcome. It is in scope in the manifest while the establish-journey contradiction is out of scope
for the same in-principle reason; that scoping is inconsistent and is recorded here rather than
quietly aligned.

**Not derivable from the specification text** — rules 19 and 20. §5 Stage 2 requires the five and four
producer non-claim strings "verbatim" and refers the reader to the corpus for the exact bytes; v0.md
does not enumerate them, and the strings §3 and §6 list are the *report* non-claims, which are
different text. §8 asks for reproduction "from this specification text alone", and for these two rules
that is not satisfiable from the text. This is a gap in the specification rather than in the corpus.

## The four rules out of scope for this corpus

Excluded with stated reasons in
[`../adequacy/privileged-mcp-action-v0.manifest.json`](../adequacy/privileged-mcp-action-v0.manifest.json).
All four are named, because an earlier draft said "two … and one" while claiming four, and the one it
left out is the one with the contested history.

1. **an unrecognised marker triple fails closed** — mutates the Stage 3 classifier, but the promise is
   the Stage 2 arm, which runs first. Rule 47 in the manifest is that promise measured at the right
   stage, and it is killed.
2. **v1 pairs with the v1 error code** — a v1 arm. Under v0 selection a `.v1` payload never enters
   observations.
3. **the marker triple's `schema` leg** — wrong stage: exact-schema selection (rule 21 above) admits
   only `.v0` observations, so the leg never decides anything on this path. `INDEX.md` records
   that this leg was credited to the corpus in an earlier draft until the argument was applied evenly.
4. **a contradicting establish journey must be reported as a finding** — its only output is a *finding*,
   and findings are not on this corpus's normative comparison surface. See rule 14 above for the
   inconsistency this creates.

## Reaching the person who actually does the work

This file is in the repository. The invited implementer walks the clean-room path
and receives a tarball, and **`candidate.4` does not contain it**. An erratum that
does not travel with the bytes a stranger downloads is a record for us rather than
a notice to them, which is the difference between the IETF putting errata on an
RFC's page and a maintainer noting a defect in a commit message.

The whole file cannot travel with the pack. It names which case isolates which
rule, and the pack deliberately omits semantic case names, expected outcomes and
the generator. Shipping it would hand over the answers the pack exists to withhold.

So the pack's own README carries the **scope statement without the
attributions**: at most seven rules distinguishable, twenty-three not discriminated,
do not claim more, and say which of the twenty-three you implemented anyway. It
first ships in the `candidate.5` pack. `candidate.4` is released and is not
modified; reaching the people holding it is a decision about
[#1840](https://github.com/Rul1an/assay/issues/1840) rather than about this file.

## Reading this before an implementation freeze

**Permitted, and disclose it.** This file names which rule each vector isolates, which is slightly more
than the vector filenames already carry — `bad-105-observation-binding-mismatch` does not say the
divergence is on the digest leg rather than the tool-name leg, and the table above does. That is a
small cost to independence and a large gain in knowing what the exercise establishes, so it is allowed
rather than forbidden, and [`IMPLEMENTATION-REPORT.template.md`](IMPLEMENTATION-REPORT.template.md)
asks whether it was read.

## What this changes for an implementer

The run and the expectations of the earlier fourteen cases are unchanged, and a reproduction is still
the only independent evidence that the specification text is sufficient to build against.

Two things do change, and an earlier draft of this file said "nothing about the exercise" while both
were already true. The report template carries a scope field, so the claim is written down rather
than invented. And reading this file before a freeze is a disclosure question, answered above.

A reproduction distinguishes at most the seven rules named. Anyone stating more than that — including
us — is overstating what sixteen vectors measured.

**What the corpus cannot ask for, and we can.** Twenty-three of these rules will get no evidence from
any reproduction of this corpus. If you implemented them anyway, say which in your report. That is
information no vector can extract, it costs nothing to supply, and until a later corpus exists it is
the only route by which any of the twenty-three gets any evidence at all.

## Two smaller things a reader should know

**The expectations are not digest-pinned.** `corpus_digest` is sha256 over the vector bundle bytes and
does not cover `MANIFEST.json`'s `expected` block. v0.md §8 says accurately that any edit to any vector
changes the digest, and is silent on the expectations. This file leans on digest immutability to
justify recording rather than fixing, so the limit of that immutability belongs here.

**Adding this file moved nothing.** The digest is computed at
[`gen_vectors.py:429`](gen_vectors.py) over concatenated vector hashes from an in-code list, with no
directory scan anywhere, and the clean-room pack's rendered-set digest is likewise over vector digests
only. Verified by recomputation and by running the activation-kit suite with and without this file.

## How this was found

Not by inspection. By mutation adequacy: delete one declared rule from the implementation, rebuild, and
see whether the corpus notices. A rule the corpus cannot notice is a rule it cannot ask a third party
to implement.

The first three declarations of that measurement were themselves wrong — the first declared three rules
and scored nothing, the second declared eight and published a pattern claim that an adversarial
re-measurement refuted. The first draft of *this file* then quoted the tool's denominator as though it
were the reader's, understating the undiscriminated set by two; the second draft got the structural
barrier exactly backwards and counted a sixth isolated rule that does not isolate for a third party.
`../INDEX.md` carries that sequence, including the run whose control survived and which therefore said
nothing at all.

<!-- BEGIN CHECKED NUMBERS -->

## Checked numbers

The generated measurement line above comes directly from [`adequacy/results.json`](../adequacy/results.json) through
[`adequacy/project_published_numbers.py`](../adequacy/project_published_numbers.py). The third-party interpretation remains editorial and is not presented as a producer measurement.

```json
{
  "not_derived": [
    {"token": "23.3%", "reason": "editorial third-party numerator: producer killed minus one, over the producer's scored denominator; not a producer measurement"},
    {"token": "16.7%", "reason": "candidate.4's editorial third-party figure for corpus sha256:cb58ce91, kept as that corpus's record; not a measurement of the current corpus"},
    {"token": "14 of 14", "reason": "a reproduction result reported on #1840 against candidate.4, quoted as that corpus's record; not an adequacy measurement"},
    {"token": "Thirty declared in-scope rules", "reason": "the producer's scored denominator (killed + survived + silent) restated in words; the generated block above states it in digits"},
    {"token": "thirty", "reason": "word-form repetition of that denominator"},
    {"token": "at most seven", "reason": "editorial third-party distinguishability judgement"},
    {"token": "twenty-three", "reason": "editorial complement of the third-party judgement"},
    {"token": "at most five", "reason": "candidate.4's editorial third-party judgement, kept as that corpus's record"},
    {"token": "Twenty-five", "reason": "candidate.4's editorial complement, kept as that corpus's record"}
  ]
}
```

<!-- END CHECKED NUMBERS -->
