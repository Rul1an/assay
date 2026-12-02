# Assay conformance corpora

One front door over every published corpus in this workspace, plus what each one
does and does not establish.

```bash
python3 conformance/run_all.py                     # stdlib suites only, no toolchain
python3 conformance/run_all.py --with-cargo        # also the Rust-driven corpora
python3 conformance/run_all.py --json              # machine-readable report
python3 conformance/run_all.py --require-complete  # exit 3 if global complete is false
python3 conformance/run_all.py --require-complete --completion-scope required --with-cargo
    # required CI (Linux test job after Test Workspace)
```

Plain inventory mode — `python3 conformance/run_all.py`, with or without `--json` — is **not a completeness gate**. Exit 0 means no executed suite graded `false` or `unproved`. It does not mean every declared suite ran. `--require-complete` without a scope still uses global `complete` (`executed == declared` over every declared suite). `--completion-scope required` is only valid together with `--require-complete` and exits 3 on `required_complete`. Global `complete` stays the all-declared (10) fact and is still false on this tree. That is repository execution coverage, not semantic completeness of any corpus.

Standard library only. No Assay import, no pip install, no network.

The runner's own behaviour is tested in `conformance/tests/test_run_all.py`
(`python3 conformance/tests/test_run_all.py`), including every path that must
grade `false` or `unproved` rather than pass silently.

## The corpora

The table is the public projection of [`registry.json`](registry.json). Edit that file,
not this table. A matching gate fails when they drift. That match is repository
inventory coverage, not semantic completeness of any corpus.

<!-- BEGIN REGISTRY INVENTORY -->
| Corpus | Vectors | Runner | Maturity |
|---|---|---|---|
| [`privileged-mcp-action-v0`](privileged-mcp-action-v0/) | 16 (7 accept, 9 reject) | **needs a candidate** | frozen, digest-pinned, open reproduction request ([#1840](https://github.com/Rul1an/assay/issues/1840)) |
| [`privileged-mcp-action-v1`](privileged-mcp-action-v1/) | 7 (4 accept, 3 reject) | **needs a candidate** | published profile corpus; no candidate-neutral runner registered |
| [`privileged-mcp-action-producer`](privileged-mcp-action-v0/) | one-decision write + two-decision still importable | `cargo test -p assay-cli --bin assay producer_lane_` | producer writes record shape; does not call the verifier |
| [`privileged-mcp-action-verifier`](privileged-mcp-action-v0/) | 16 (7 accept, 9 reject) | `cargo test -p assay-cli --test conformance_privileged_mcp_action conformance_corpus_reproduces_all_expected_outcomes` | distinct id from `privileged-mcp-action-v0` ([#1840](https://github.com/Rul1an/assay/issues/1840)) |
| [`privileged-mcp-action-projection`](privileged-mcp-action-v0/) | - | **not selected** | no projector; producer_reported/incomplete cannot be upgraded to confirmed |
| [`privileged-mcp-action-e2e`](privileged-mcp-action-v0/) | 1 golden path | `cargo test -p assay-cli --bin assay e2e_lane_` | one produced bundle then verifier; not corpus 16/16 |
| [`mcp-jsonrpc-id-conformance`](../examples/mcp-jsonrpc-id-conformance/) | 3 | stdlib, `check.py reproduce` | published pack; carries a positive control |
| [`rfc8785` canonicalization](../crates/assay-canonical/tests/vectors/rfc8785.json) | 31 | `cargo test -p assay-canonical --test rfc8785_conformance` | prerequisite vectors; vendored byte-identical into the clean-room pack |
| [`mcp-era-parity-v0`](../crates/assay-core/tests/fixtures/mcp-era-parity-v0/) | 18 (+2 equivalence pairs) | `cargo test -p assay-core --lib mcp::era_parity_tests` | **exploratory** — deliberately lower than the frozen corpus |
| [`observed-effect-v0`](https://github.com/Rul1an/observed-effect-v0) | 14 cases | its own repository | published separately; stdlib recompute + `corpusDigest`. Adequacy measured — see below |
<!-- END REGISTRY INVENTORY -->

Related but not a corpus in this table: [RGE-Bench](https://github.com/rge-bench/rge-bench)
is maintained in its own repository under its own machine-checked neutrality guard,
and carries its own [`REPRODUCTIONS.md`](https://github.com/rge-bench/rge-bench/blob/main/REPRODUCTIONS.md).

## Implementation registry

[`implementations.json`](implementations.json) is a static, fail-closed list of
declared candidate images for `privileged-mcp-action-v0`. Each image is written
as `name@sha256:` plus sixty-four lowercase hex digits. Authorship is a typed
object: `human` is explicit; `agent-assisted` and `agent-generated` require a
non-empty model and prompt strategy. Language is the other independence axis.
A digest addresses bytes; it does not authenticate the publisher. A row does
not prove that the image is safe, reproducible, independent, or conformant,
and this check does not pull or run it.

```bash
python3 conformance/implementations.py
python3 -W error::ResourceWarning conformance/tests/test_implementations.py
```

## How a suite is graded, and why two values are not enough

A boolean cannot tell a reader whether a check ran and disagreed or was never
reached, and those need different repairs.

| Grade | Meaning |
|---|---|
| `proved` | the suite ran and agreed with its own pinned expectations |
| `false` | the suite ran and **disagreed** — a real, reportable divergence |
| `unproved` | an execution condition stopped the evaluation |

`unproved` is only ever produced by an execution state the runner observed: a
missing toolchain, an unreadable corpus, a non-zero exit with no parseable
report, or a test filter that selected nothing. It is **never** inferred from a
primary check that ran and failed, because that would report more than the run
established. Where a run mixes states, the worst one wins.

Exit codes, with `false` taking precedence over `unproved`:

| Code | Condition |
|---|---|
| `0` | no suite graded `false` and none graded `unproved` (plain mode ignores incompleteness) |
| `1` | **at least one suite graded `false`**, regardless of any `unproved` or incompleteness |
| `2` | no suite graded `false` and at least one graded `unproved` (incompleteness does not override) |
| `3` | `--require-complete`, the selected completeness fact is false, and no suite graded `false` or `unproved`. Default scope uses global `complete`; `--completion-scope required` uses `required_complete`. |

A run with both a `false` and an `unproved` suite exits `1`: a checked disagreement is a
stronger, more actionable result than a check that could not complete. `--require-complete`
never hides that: incomplete+`false` is still `1`, incomplete+`unproved` is still `2`. Exit
`3` is only incompleteness after those measured signals. The inventory and executed
outcomes are still printed. Without the flag, incompleteness does not change the exit.

## Suites that do not run, and why that is not a pass

Three states are **declared, never inferred**, and always printed in the summary:

- `needs_candidate` — `privileged-mcp-action-v0` is a clean-room gate whose
  `score_candidate.py` requires `--entrypoint`, an outside implementation.
  `privileged-mcp-action-v1` likewise has no candidate-neutral runner registered;
  invoking the shipped Assay verifier would exercise the author implementation.
  There is no self-run for either corpus: a corpus that scores itself answers a
  question nobody asked.
- `not_selected` — a Rust-driven corpus when `--with-cargo` was not passed.
- `external` — the corpus lives in another repository.

"The suite agreed" and "nothing exercised the suite" must never print
identically. That is the same rule the corpora themselves enforce on the
implementations they grade, applied to the runner that grades them.

## What a green run does and does not establish

A green run says every suite that **executed** reproduced its own pinned verdicts
on this checkout. It does not say every declared suite ran: inspect `complete`
and `executed/declared` in JSON, or `complete` in terminal output. `worst_executed_grade`
is the worst grade among suites that ran; it is not a completeness signal. It also says
nothing about:

- **independence** — everything here was authored in this workspace. Agreement
  with yourself is not evidence.
- **interoperability** — no cross-implementation fixture is exercised.
- **completeness** — outcome coverage is not rule coverage. A corpus can reach
  every declared outcome while a rule never decides anything, because another
  rule reaches the same outcome first on every vector it would have caught.
  Mutation adequacy is the criterion that catches that; RGE-Bench measures it
  with `scripts/check_rule_liveness.py` and the corpora in this table do not yet.

## Claim vocabulary

Where a reproduction is recorded, it uses an
[ACM Artifact Review and Badging](https://www.acm.org/publications/policies/artifact-review-and-badging-current)
classification because the distinction is easy to blur and ACM already drew it.
These are **ACM-aligned classifications, not ACM-awarded badges**. Note the terms
are the reverse of the common intuition:

**These one-line glosses are abbreviations, not the criteria.** The badges carry
requirements this table does not restate: *Artifacts Available* needs an archival
repository, a unique dereferenceable identifier and a plan for permanent
accessibility; *Artifacts Evaluated — Functional* additionally needs the artifact
to be documented, consistent, complete and exercisable, so running a checker over
shipped vectors does not on its own earn it. Read the criteria at the source
before claiming a badge; the column below only says which distinction is meant.

| Class | Distinction meant here |
|---|---|
| Artifacts Available | the artifact is published and permanently retrievable |
| Artifacts Evaluated — Functional | the artifact runs and produces its own stated result |
| **Results Reproduced** | a different team obtained the result, **using** the author's artifacts |
| **Results Replicated** | a different team obtained the result **without** the author's artifacts |

Running a published checker over its own shipped vectors is aligned with
*Artifacts Evaluated -- Functional*; this project does not award that badge.

**Where the ACM frame stops short, stated rather than glossed.** ACM artifacts
explicitly include software, scripts, input datasets and raw data. A conformance
corpus is therefore an author-supplied artifact, not an exception to that
definition. An outside party who writes an implementation from the specification
text alone, imports none of the author's code, and recomputes every expected
outcome from the inputs is still *Results Reproduced* under a strict reading,
because the run uses the author's vectors. *Results Replicated* would require
obtaining the result without the author's artifacts and therefore cannot describe
a run that scores this corpus.

The fact worth reporting has no ACM badge: **independent implementation,
author-supplied vectors, expected outcomes recomputed from inputs alone.** That
is what [#1840](https://github.com/Rul1an/assay/issues/1840) asks for, and it is
more informative than either badge on its own.

## Mutation adequacy, measured on ourselves

[`corpus-adequacy`](https://github.com/corpus-adequacy/corpus-adequacy) asks a different question from the runner above:
not *do these corpora reproduce their own verdicts*, but **can an implementer
delete a declared rule, still reproduce the pinned outcomes, and be
indistinguishable from a conforming implementation?** A surviving mutant is a
hole in the contract rather than a gap in confidence, so the bar is 100% of the
rules the author declared.

The results below include the ones that do not flatter us, because a tool that
audits corpora is worth nothing if its author has not survived it.

**"Unexercised" below always means unexercised *by the published corpus*, never
unexercised in our tree.** The two come apart, and the difference is the whole
point: a rule our unit tests cover but our vectors cannot discriminate is one our
implementation gets right and our corpus cannot ask a stranger to get right. Such a
rule is a hole in what the corpus *transmits*, not a defect in what we ship, and
the rows below say which of the two they mean.

| Corpus | Runner | Result |
|---|---|---|
| `mcp-jsonrpc-id-conformance` | module | **6 of 10 in scope (60.0%), 4 survivors, 7 out of scope.** The first score was **4 of 4** over the presence/null arms alone. The positive control is a string id and RequestId is string or number, so the type arms belong in the denominator: string is isolated, number and bool are not. The envelope rules outside that denominator were re-checked against the three published messages; none of them moves an outcome, and the reasons still hold |
| [observed-effect-drift-consumer](https://github.com/Rul1an/observed-effect-v0) @ `dc10fad0c` | batch | **14 of 23 in scope (60.9%), 9 survivors.** The first score was **4 of 5** over merge-policy rules only. The 14 case names announce the recompute, advisory, and profile rules as well. The original survivor remains (the body can be read whether or not the ref recomputed); the new ones are the fail-closed recompute siblings the cases never present, the RFC 8785 UTF-16 key-order rule the consumer claims but no body isolates, and a redacted-field conjunct that `incomplete_missing_non_claims` does not distinguish from a missing field |
| `privileged-mcp-action-v0` | process | **8 of 30 in scope (26.7%), 20 survivors, 4 out of scope.** Declared three times before it said anything true. First three rules and *no result*; then eight read off the verifier path, scoring 50%, published with a pattern claim. **The denominator was the finding, not the score.** An adversarial re-measurement deleted a further set of promised rules in one build and reproduced every outcome and every claim matrix, so the declaration grew from eight in-scope rules to twenty-five and the score fell. On 2026-09-10 three more were declared, one per record family: each record is selected only on its exact `.v0` schema. The observation one is the rule that makes the triple's schema leg unreachable. All three survive, which lowered the score again. All six rules the corpus does isolate are now declared, and all six are killed. Measured on the surface the corpus itself declares normative, after a lock and a HEAD check closed a cross-run contamination. See below. On 2026-12-01 the corpus became `candidate.5`: two vectors contributed on #1840, one per Stage 3 marker leg, took both legs from known hole to killed and left no known hole, so the denominator now counts every declared in-scope rule. Eight rules are killed, which is the score shown at the start of this row, and for a third party seven of them isolate ([ERRATA.md](privileged-mcp-action-v0/ERRATA.md)). **This is the corpus carrying our live reproduction request ([#1840](https://github.com/Rul1an/assay/issues/1840))** |
| `rfc8785-canonicalization` | batch (test-names) | **4 of 4 in scope (100.0%), 0 survivors.** The denominator is exactly four author-declared rules in the pinned `serde_jcs` dependency: UTF-16 object-key ordering, ECMAScript-compatible number serialization, section 3.2.2.2 Unicode string emission, and section 3.2.2.2 solidus non-escaping. The wrapper swap remains a separate control. This is not RFC certification, corpus coverage, or full implementation adequacy |
| [rge-bench](https://github.com/rge-bench/rge-bench) @ `c51c5af18` | module | **51 of 54 in scope (94.4%), 3 survivors, 2 declared equivalent, 1 out of scope.** The first score was **30 of 30** over the hand-written table in `scripts/check_rule_liveness.py`. [ADMISSION.md](https://github.com/rge-bench/rge-bench/blob/main/ADMISSION.md) already says that table is not checked against the rules `ref_example.py` contains. The missing rules were discriminable: the strength ladder (the ceiling ladder's sibling — the same shape that hole already had), the AND conjuncts scored as one mutant, and the soft-digest and replay-equality fallthroughs. The three survivors include a claimed contract-edge (`True` is not `1`) that no vector isolates |
| `mcp-era-parity-v0` | — | **not measurable today.** Driven by Rust *tests* without a per-vector verdict |

Two of these corpora live in repositories this one does not own, so their rows
name the commit measured. That is not a freshness claim and cannot be: those
repositories move without this diff seeing it. It is the opposite: a score against a
named commit stays permanently true of that commit, and without one the sentence
was true of nothing in particular. Both were
published unpinned until 2026-08-20; `check_published_numbers.py` now refuses a
measurement of an out-of-tree corpus whose commit no published document names.

**Five measured, zero control-only, one not measurable.** Stated rather than
rounded up — and this line has now been wrong in both directions on the same day.
It read *four measured* while `privileged-mcp-action-v0` was scoring nothing; it
was corrected to *three*; and it is four again only because that corpus was then
declared properly and finally produced a number. That number was 50% of eight
declared rules; the current typed row above now makes it the worst on
this page by a wide margin. It fell because the denominator became honest, not
because the corpus changed. Both
corrections are left visible, because a table whose purpose is to publish
unflattering results should show its own edits.

The same under-declaration then showed up on the other three scored rows. Each
first score was a number about the rules the author happened to list, not about
the rules the implementation has: 4 of 4 over four of ten id-field arms; 4 of 5
over merge-policy while the 14 cases name recompute and profile; 30 of 30 over a
hand-written table that ADMISSION.md already warned was unchecked against
`ref_example.py`. Those three rows now score the larger denominator and the
numbers went down, which is the point. `privileged-mcp-action-v0` took the same
treatment last and hardest: eighteen further in-scope rules are now declared
individually, taking its denominator from eight to twenty-five. Two of those
eighteen were added last and are the only correction today that moved a number
**up**: an independent count named six isolated rules where this manifest
declared four, and the two missing ones — the Stage 2 unknown-schema arm and the
decision vocabulary — are both killed. One of them is the measurement this
manifest's own out-of-scope note had asked for and never ran.

### The v0 corpus isolates six rules and leaves most of the rest free

*This section is the record for `candidate.4`'s fourteen vectors (`sha256:cb58ce91…`).
`candidate.5` added two vectors and moved two rows of the triple table below; the update at the end
of that table says what changed.*

A section here previously claimed the survivors were **"one gap wearing four
faces"** — that wherever a v0 rule has sibling members the corpus discriminates
exactly one and leaves the rest free. It was a tidy claim built on four data
points, it was published, and an adversarial re-measurement refuted it. The
replacement is below rather than an edit, because the shape of the error matters
as much as the number: a pattern that explains four observations and flatters the
author is not a finding, it is a hypothesis that was never attacked.

**The decisive experiment.** Rule deletion here is monotone — every one of these
mutants only makes the verifier more permissive — so the rules can be deleted
together. Twenty-three were: both cardinality siblings, the `reason` and
`drift_state` vocabularies, both non-empty tool-name checks, the observation
response digest, all three `caller_visible_error` member-presence rules, both
`non_claims` checks, both establish checks, `marker_not_backed`,
`marker_digest_unbindable`, `event_type_schema_mismatch`, the
in-namespace-type arm, the binding tool-name leg, the establish contradiction,
and all three legs of the marker triple.

**All fourteen outcomes and all five claim matrices reproduced exactly.** The
only difference anywhere in the corpus was one finding string, and findings are
not on the comparison surface the corpus declares.

Reproduced here independently, and the reproduction is narrower than the sentence
above so it is stated as it ran: **nineteen** of the twenty-three applied
simultaneously, and all fourteen vectors were byte-identical on
`[bundle_integrity, verdict, claims]`. The other four could not join the composite
because they share an anchor with a rule already in it — `31/32/33` are three
replacements over one line, as are `44/45/46`. Each of those four is scored a
survivor on its own in the per-mutant run below, so the twenty-three-way
conclusion holds; the nineteen-way deletion is simply what was actually executed
in one build.

So an implementer can delete twenty-three rules the profile promises, reproduce
the pinned digest, and be indistinguishable from a conforming implementation.
The corpus isolates six: decision cardinality, the decision vocabulary,
unknown-schema-fails-closed, the decision `target_digest`, the `fail_closed`
derivation, and the binding pair's digest leg.

**Twenty-three deleted is not twenty-three new.** Five of them restate rules this
manifest already declared, and two are out of scope — one wrong-stage, one
undiscriminable in principle. Sixteen were new, in scope and undeclared, which
puts the honest in-scope denominator at twenty-four rather than the eight it had
been. The distinction is recorded because the larger number was the one that
flattered the finding, and this page has spent the day leaning the other way.

**What survived of the old claim, and what did not.** Three of its four table
rows hold: cardinality, the `is_sha256_digest` call sites, and the `&&` chain of
the binding pair each do discriminate one sibling and leave the others free. The
fourth row was wrong on its *caught* side. Of the marker triple's three legs the
corpus discriminates **none**:

| leg | why no vector reaches it |
|---|---|
| `origin` | `gen_vectors.py:103` hard-codes `assay-proxy`; it is the only marker construction site |
| `code` | the same line hard-codes `-32042`, with no generator parameter |
| `schema` | decided earlier, at Stage 2 — under v0 selection only `.v0` payloads ever enter `observations`; that selection rule is itself undiscriminated (declared mutant 49) |

The schema leg was credited to the corpus in the same document that, two entries
away, used precisely this wrong-stage argument to rule a different mutant out of
scope. The argument was available and was not applied where it was inconvenient.

**Update, `candidate.5` (2026-12-01).** The `origin` and `code` rows no longer
hold. A patch contributed on [#1840](https://github.com/Rul1an/assay/issues/1840)
made `observation_record()` take both members and added `ok-006` (origin
`other-proxy`) and `ok-007` (code `-32041`). Each is a minimal pair against
`ok-001`, checked on the bundle payloads. Re-measured at the commit that carries
them, both legs went from known hole to killed, each moved by exactly one vector,
and no other verdict changed: eight killed, twenty survivors, two silent, no known
holes. The `schema` row stands. Of the triple's three legs the corpus now
discriminates two, so the generalisation below, at most one member per family, was
a property of the fourteen vectors and not of the profile.

The generalisation that does survive is weaker and duller: **at most one member
per family, and often zero.** Five families discriminate none — the triple legs,
the two `check_non_claims` call sites, the two non-empty tool-name checks, the
two `check_establish` rules, and the three `caller_visible_error` member-presence
rules. "One vector per failure mode" is also false as counted: `bundle_integrity`
carries two vectors, and `bad-108` fires two rules while being the only input for
one of them, which is why `marker_not_backed` is masked and survives deletion.

One rule is undiscriminable **in principle** by this corpus rather than in
practice: `establish_journey_contradiction`. The profile calls the contradiction
set normative and requires a finding, and a finding is the rule's only output —
so no vector could isolate it without changing what the corpus compares.

**Two method errors found in the same pass, both ours.**

The manifest scored on `[bundle_integrity, verdict, reason_code]` while the
corpus states its own surface in `MANIFEST.json`: *"expected.bundle_integrity,
expected.verdict and expected.claims are the normative comparison surface;
first_failure_informative is this generator's own vocabulary and is informative
only."* So the measurement read the member declared informative and omitted the
member declared normative. It was simultaneously weaker (a mutant flipping
`ok-005`'s claim cell from refuted to confirmed survived the harness while the
corpus kills it) and wider (`reason_code` separates `bad-101` from `bad-109`
where the corpus does not). Corrected, and re-measured on the declared surface.

Two adequacy runs then contaminated each other on one working tree, each finding
the other's mutant applied to a file it had not touched, and one produced a
believable `6 of 8 (75.0%)` where clean re-runs give `4 of 8`. `corpus-adequacy`
now takes an exclusive lock before the dirty check and compares every captured
original against `git show HEAD:<path>` at capture time, because the lock alone
still left the window open. Every number on this page was re-measured after that
landed.

**The monotonicity argument, so it can be attacked rather than trusted.** Each of
the twenty-three is a pure deletion that can only remove findings, and the outcome
tuple depends only on whether the finding set is empty. So for rule sets `S ⊆ T`,
`F(T) ⊆ F(S)`: if deleting all twenty-three reproduces every outcome, each single
deletion must too. The condition a reader should push on is a deletion that *adds*
findings — widening the marker triple makes more observations classify as markers,
which can newly reach the binding check. That is why the three triple-leg mutants
were not rested on the argument; each was built and run on its own, and each
survived on its own. The argument also requires `claims` on the comparison
surface, which is the second reason the surface error above mattered.

**Not fixed here.** Closing any of this needs new vectors, and a new vector moves
a digest that [#1840](https://github.com/Rul1an/assay/issues/1840) publishes as a
reproduction target. Whether that is answered by an addendum corpus at a second
digest or by leaving v0 pinned and honest is a contract decision rather than a
tooling one.

### RFC 8785: dependency rules and wrapper control

`crates/assay-canonical/src/jcs.rs` is a thin wrapper that delegates to `serde_jcs`.
The wrapper declares no independent serialization rules. The measured rules belong
to the pinned `serde_jcs` dependency: UTF-16 object-key ordering,
ECMAScript-compatible number serialization, and section 3.2.2.2 Unicode string
emission. The result row above reports that bounded declaration, not the wrapper
or every rule in RFC 8785.

The wrapper swap is a separate control, not a scored rule. It asks a different
question: **does the corpus catch a wrong delegate?**

That control was not invented for this measurement. `tests/rfc8785_conformance.rs`
documents it in prose at the top of the file: swap `serde_jcs::to_vec` for
`serde_json::to_vec` and at least 8 of 31 vectors must fail, with
`keyorder_utf16_vs_codepoint` among them, because that is the only vector where
code-unit, code-point and byte order disagree. The file says the property is
written down "so it stays checkable rather than remembered".

**It was remembered, not checked.** Run for the first time on 2026-08-19 it holds
exactly: `8 of 31 RFC 8785 vectors diverged`, and the named vector is among them.
That is now executable rather than a paragraph.

What the control does **not** establish is coverage of RFC 8785 itself. It shows
the corpus bites against **one** wrong implementation. The dependency measurement
separately exercises its declared near-misses; neither result establishes RFC
certification, full corpus coverage, or implementation-wide adequacy. Other
plausible changes outside that declaration remain unmeasured.

Every manifest must declare at least one **control** — a mutation on the same
path that MUST be killed. All-survivors because a corpus is weak and
all-survivors because nothing was ever measured print identically, so without a
control a zero says nothing. Controls are excluded from the score, and a control
that survives fails the run with every other verdict declared meaningless.

### Where the adequacy tool lives, and why not here

The measurement tool is **not vendored in this repository**. It lives at
[`corpus-adequacy/corpus-adequacy`](https://github.com/corpus-adequacy/corpus-adequacy),
in its own organisation, and this repository keeps only the **manifests** that
describe our corpora to it.

```bash
git clone https://github.com/corpus-adequacy/corpus-adequacy   # as a sibling of this repo
python3 ../corpus-adequacy/corpus_adequacy.py conformance/adequacy/<name>.manifest.json
```

Two reasons, and the second is the one that decided it.

**One implementation.** Two copies of a measurement drift, and the copy that
drifts is the one that stops measuring. That is the same rule this workspace
applies to canonicalization and to DSSE pre-authentication encoding. The
duplication had already begun within a day: the vendored copy and the extracted
one disagreed on their schema ids before either had been used in anger.

**An instrument offered to peers may not be vendor-named.** The schema id was
`assay.corpus_adequacy.manifest.v0`, and it is now `corpus-adequacy.manifest.v0`.
That id ends up inside another project's manifest. `rge-bench`'s own
`check_public_surface.py` — a neutrality guard written in this workspace —
rejected the vendored id on exactly that ground, which is a stronger signal than
any outside comparison because it is our own rule applied to a case we had not
foreseen.

`conformance/bounded_run.py` stays here and is duplicated upstream. It serves
`run_all.py`, which is this repository's own runner, so both copies have a live
local caller. That is a known duplication rather than an unnoticed one.

<!-- BEGIN CHECKED NUMBERS -->

## Checked numbers

The generated values above come directly from [`adequacy/results.json`](adequacy/results.json) through
[`adequacy/project_published_numbers.py`](adequacy/project_published_numbers.py). Historical and editorial number-shaped prose is listed below with its reason; it is not presented as a current measurement.

```json
{
  "not_derived": [
    {"token": "100%", "reason": "the adequacy bar itself, not a result"},
    {"token": "4 of 4", "reason": "the superseded first mcp-jsonrpc-id score"},
    {"token": "4 of 5", "reason": "the superseded first observed-effect score"},
    {"token": "30 of 30", "reason": "the superseded first rge-bench score"},
    {"token": "50%", "reason": "the superseded privileged-action score over eight declared rules"},
    {"token": "6 of 8", "reason": "the contaminated run that motivated the exclusive lock"},
    {"token": "75.0%", "reason": "the percentage from that contaminated run"},
    {"token": "4 of 8", "reason": "the clean rerun of that superseded declaration"},
    {"token": "8 of 31", "reason": "the RFC 8785 control divergence count, not a mutation score"},
    {"token": "one not measurable", "reason": "mcp-era-parity-v0 has no per-vector verdict and therefore no measurable row"}
  ]
}
```

<!-- END CHECKED NUMBERS -->
