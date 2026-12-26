# Lint Rules Reference

`assay evidence lint` verifies an evidence bundle and then applies a fixed registry of rules to
every event in it. This page is the target of the `helpUri` that each finding carries in SARIF
output, so every rule below has a stable anchor and the emitter is tested against this file.

```bash
assay evidence lint bundle.tar.gz --format sarif
```

**Verification runs first.** Lint never reads an unverified bundle. If verification fails the
command exits 2 and no rules run, so a lint finding always describes a bundle whose integrity
already held.

**Exit codes.** `0` no findings at or above the threshold, `1` findings, `2` verification failure,
`3` a pack could not be loaded.

## Explaining a rule

The text report prints a command under a finding. Run it to have the rule explained:

```bash
assay evidence lint --explain ASSAY-W001
assay evidence lint --pack eu-ai-act-baseline --explain eu-ai-act-baseline@1.0.0:EU12-002
```

No bundle is needed. For a built-in rule the command prints its severity, its description and a link
to its section below. A rule from a pack is found when its pack is selected, and only `cicd-starter`
is selected without `--pack`. A rule id can be short (`EU12-002`) or complete
(`eu-ai-act-baseline@1.0.0:EU12-002`). When a pack that you name with `--pack` has a rule with the
id of a built-in rule, the short id names the rule of the pack. The command exits `0` when it
explains the rule, `1` when it does not find the rule or finds more than one, and `3` when a pack
could not be loaded.

A path or a rule id with a character that a shell reads in another way is printed in quotes. The
report prints no command when it cannot show one that works: when the path or the rule id holds a
control character, when the path starts with `-`, and on Windows when the path starts with `@` or
when quotes are needed, because `cmd` and PowerShell read those in different ways.

When two packs with the same name and version hold the same rule, the definition of the last pack
runs, and that is the one the command explains. Lint prints a warning when this happens. A
compliance pack in such a pair is refused, with exit code `2` by lint and `3` by `--explain`.
A pack that you name twice is one pack, so it is no such pair. Up to 9.2.0 a compliance pack that was
named twice was refused too.

The command loads the pack again. Run it from the directory where you ran the lint. If a pack file
has changed since then, the command explains the rule as it is now.

Up to 9.1.0 the command did not know the built-in rules, and the hint left `--pack` out. If a hint
from one of those versions ends in "not found in selected packs", add the pack yourself. For a
built-in rule, read its section on this page.

## Reading a clean run

A run with no findings means no rule in the registry matched. It is not a statement that the
bundle is free of the problems these rules look for. Three of the six rules key on structural
fields that an event may simply not carry — `ASSAY-W004` needs a refusal marker, `ASSAY-W005`
needs an `approval_retained_view` field, `ASSAY-W002` needs the PII flag set — and an event that
omits the field is silent rather than clean. The secret-pattern rules match a fixed list of
literal prefixes and will not find a credential shaped differently.

A passing lint is a lower bound on what was checked, not a coverage claim.

## Source bundle correlation

Every evidence-lint SARIF run carries `runs[0].properties.bundle_id`, including runs with no
findings and runs whose findings were capped to zero. Its value is the bundle's `manifest.run_root`,
the *semantic equivalence digest* defined in
[ADR-044 §5](../architecture/ADR-044-attestation-subject-is-the-artifact.md#decision).
This is distinct from the *artifact digest* over the exact archive bytes and from the caller's run
label. Existing per-result bundle identities remain available.

A recipient can verify the transferred bundle and compare its bundle identity with the report.
This comparison detects a mismatched source reference; it does not authenticate the report's
producer or prove that the report was honestly generated. Re-running the same lint command with
the recorded binary and packs provides a separate reproduction check. SARIF remains a projection,
not canonical evidence. A missing source bundle leaves source verification incomplete.

The [executable recipient example](https://github.com/Rul1an/assay/tree/main/examples/sarif-recipient)
checks clean, finding-bearing and capped reports, an unrelated valid bundle, and damaged/missing
input controls using the existing CLI. It retains command output and binary identity for review.

## Severity and `security-severity`

Rules carry a default severity (`error`, `warning`, `note`) and security-relevant rules also carry
a CVSS-like `security-severity` used by GitHub Code Scanning to bucket alerts. The two are
independent: `ASSAY-W005` is a warning with no `security-severity`, because an unreadable approval
basis caps what a review can claim rather than describing an exploitable weakness.

---

<a id="assay-w001"></a>

## ASSAY-W001 — Subject may contain a secret

**Severity** warning · **security-severity** 7.0 · **Tags** `security`, `secrets`

Fires when `event.subject` contains any of a fixed list of literal credential prefixes, compared
case-insensitively: `sk-`, `sk_live_`, `sk_test_`, `api_key=`, `apikey=`, `token=`, `password=`,
`secret=`, `Bearer `, `AKIA` (AWS access key), `ghp_`, `gho_`, `ghs_`, `ghu_`, `ghr_`, `github_pat_` (GitHub tokens, including the App installation token every Actions `GITHUB_TOKEN` is). The
message names the pattern that matched.

**Why it matters.** A subject travels in the manifest and in every projection of the bundle. A
credential there is disclosed to everyone who can read the evidence, including anyone the bundle
is shared with for audit.

**How to fix.** Redact the value at the producer before the event is written. Rewriting the bundle
afterwards changes its content hashes and invalidates the recorded run-root digest.

**Note.** The match is a literal substring test, not a validator. It has both false positives
(`token=` in prose) and false negatives (a credential with no recognised prefix).

<a id="assay-w002"></a>

## ASSAY-W002 — PII flag set with a non-empty subject

**Severity** warning · **security-severity** 4.0 · **Tags** `privacy`, `pii`

Fires when `contains_pii` is true and `subject` is present and non-empty.

**Why it matters.** The flag is the producer stating that this event carries personal data. A
non-empty subject on such an event is the most likely place for that data to be sitting in the
clear, and the subject is the field most widely reproduced downstream.

**How to fix.** Redact or omit the subject on PII-bearing events. If the subject is genuinely free
of personal data, the flag is describing the payload only — that is a legitimate shape, and the
finding is advisory.

<a id="assay-w003"></a>

## ASSAY-W003 — Secret pattern present but `contains_secrets` is false

**Severity** warning · **security-severity** 6.5 · **Tags** `security`, `secrets`

Fires when `subject` matches any pattern from the `ASSAY-W001` list and `contains_secrets` is
false.

**Why it matters.** This is a disagreement between what the producer declared and what the record
contains. A consumer filtering on `contains_secrets` to decide what may be shared will treat the
event as safe, so the flag being wrong is worse than the secret being present and declared.

**How to fix.** Correct the producer so the flag reflects the content, then redact.

**Note.** `ASSAY-W001` and `ASSAY-W003` share one pattern list, so an undeclared secret raises
both: one for the disclosure, one for the mislabelling. They are not duplicates.

<a id="assay-w004"></a>

## ASSAY-W004 — Refusal observation not backed by a decision record

**Severity** warning · **security-severity** 4.0 · **Tags** `security`, `enforcement`,
`attribution`

Fires when an event carries a proxy refusal marker and the bundle contains no
`assay.enforcement_decision.v0` record with a `deny` decision bound to the same
`(tool_name, target_digest)` pair. Two distinct messages:

- **unbacked** — no decision record for that key at all.
- **contradicted** — a decision record exists for that key and says `allow`.

**Why it matters.** "The call was denied" is an attribution claim: it says an enforcement point
acted. Without a digest-bound decision record, the observation asserts an actor that left no
trace. The contradicted case is stronger — an audit record and the enforcement record disagree
about the same digest, and that conflict is itself the finding.

**How to fix.** Ensure the enforcing component emits `assay.enforcement_decision.v0` bound to the
same target digest the refusal marker uses. A refusal recorded by one component and a decision
recorded by another must agree on the digest, or they cannot be joined.

<a id="assay-w005"></a>

## ASSAY-W005 — Approval basis declares an unreadable retained view

**Severity** warning · **Tags** `retention`, `review`, `sufficiency`

Applies only to `assay.enforcement_decision.v0` events that carry an `approval_retained_view`
field. An absent field is not a finding — the record makes no retained-view claim, so the rule is
out of scope.

Silent for the one readable value, `structured_meta_jcs`, which is a digest-recomputable
structured basis. Every other value is treated as not readable, fail-closed, in three cases:

| declared view | reading | recovery |
|---|---|---|
| `encrypted` **with** `approval_plaintext_commitment` | `opaque_bindable` | a later disclosure is checkable against the commitment |
| `encrypted` **without** the commitment | `opaque_unbindable` | key disclosure, and possibly other paths — see below |
| unknown value, empty string, or non-string | fail-closed | correct the producer |

**Why it matters.** A content-review claim over an approval nobody can read is not a review. The
rule caps such claims at *incomplete* rather than rejecting the bundle, because integrity is a
floor and never a lift: a bundle can verify perfectly and still not support the claim being made
over it.

**Opaque to the reviewer is not confidential against others.** The recovery path for an
`opaque_unbindable` view is not exhausted by key disclosure. Whether a ciphertext is closed is a
property of the crypto system, not of the retained record, and for some classes a third party
obtains the plaintext with no key holder involved. Two consequences: a named
`approval_encryption_key_holder` bounds who can *review* the basis and says nothing about who can
*read* it, and a bundle that lints clean may still carry third-party-recoverable content — the
[`ASSAY-W001`](#assay-w001) check is a narrow subject-pattern heuristic and neither validates nor
decrypts retained approval payloads. Treat publishability as a separate question from
reviewability.

**How to fix.** Emit `structured_meta_jcs` where the approval basis is structured. Where the body
genuinely must be encrypted, emit `approval_plaintext_commitment` alongside it so a later
disclosure can be bound to what was approved at the time.

<a id="assay-i001"></a>

## ASSAY-I001 — Source does not follow the URN convention

**Severity** note · **Tags** `convention`, `format`

Fires when `event.source` starts with neither `urn:` nor `https://`.

**Why it matters.** Convention only. A source that is neither a URN nor an absolute URL is not
resolvable or globally unique, which makes correlation across bundles from different producers
unreliable.

**How to fix.** Use `urn:` for logical producers and `https://` where the source is a real
resolvable endpoint.

---

## Truncation disclosure

When a run produces more findings than the configured cap, the report discloses it in two places:

- `run.properties.appliedCap` — the ceiling in force, declared on every run whether or not it was
  reached, so silence is never ambiguous between "no bound" and "a bound that did not fire".
- a `toolExecutionNotifications` entry at `warning` carrying `droppedCount` — emitted only when a
  drop actually occurred.

`executionSuccessful` stays `true` on a truncated run. Per SARIF §3.20.21 an `error`-level
notification asserts the run failed; a bounded report over a complete analysis is not a failed
run, and reporting it as one would make a deliberate policy indistinguishable from an
environmental fault.

This shape follows the cross-emitter envelope agreed in
[`aliksir/claude-code-skill-security-check#24`](https://github.com/aliksir/claude-code-skill-security-check/issues/24),
where the split between run-level configuration and run-specific event was settled.

## Where `helpUri` points

Since 5.2.0 a `helpUri` points at this page in the release tag of the version that wrote the report.
A consumer that reads an old SARIF file gets the text of that release. Reports from earlier versions
point at a docs site, which does not keep the text of a release.
