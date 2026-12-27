# Privileged-action evidence

This is the index for how Assay records and reviews privileged in-application actions an agent takes
through MCP tool calls. Kernel and network enforcement see that an agent connected to a host; they do
not see that, through a tool call, it added a deploy key to a repository or a member to a workspace.
That is the gap this set of records covers. The verification contract over these records for a
single privileged call is the [Privileged MCP Action Evidence Profile (v0)](../profiles/privileged-mcp-action/v0.md),
an experimental open profile with its own conformance corpus. The command that checks a bundle
against it, its report outcomes and its exit codes are described in the
[verifier CLI contract](../profiles/privileged-mcp-action/verifier-contract.md).
The [reproduction register](#reproduction-register-for-privileged-mcp-actionv0) links the two SpatialRuntime runs to their v0 inputs and results.

The pieces compose into one chain, fed by two sibling paths that coexist: an enforcing path and an
observe path. This is additive; neither path migrates to or deprecates the other.

The enforcing path (the opt-in `assay-mcp-server proxy-enforce` mode, shipped in assay v3.24.0)
decides each privileged `tools/call` before forwarding and records the decision as evidence:

```text
tools/call under review
  -> pre-call manifest-establish journey      (assay.manifest_establish.v0, establish path only,
                                               never the verdict)
  -> fail-closed allow or deny, with reason   (assay.enforcement_decision.v0)
  -> caller-visible deny observation          (assay.denied_call_observation.v1, opt-in sibling)
```

The observe-path carriers record and review what was seen around a call:

```
observed tool call
  -> classified privileged action            (tool-decision surface)
  -> declared-vs-observed diff                (declared tool surface)
  -> was the credential scope appropriate?    (credential-scope)
  -> how strong is the side-effect evidence?  (side-effect ladder)
  -> did the tool manifest drift?             (manifest-drift, coarse gate)
```

## Record types

| Record | What it carries | Reference |
|--------|-----------------|-----------|
| `assay.enforcement_decision.v0` | the enforcing proxy's per-call allow or deny: decision, precedence-pinned reason, `fail_closed`, drift state, credential alias (never the token) | [mcp-upstream-proxy-enforcement.md](mcp-upstream-proxy-enforcement.md) |
| `assay.manifest_establish.v0` | the bounded pre-call re-list journey (establish path and run outcome), kept separate from the verdict | [mcp-upstream-proxy-enforcement.md](mcp-upstream-proxy-enforcement.md) |
| `assay.denied_call_observation.v1` | opt-in caller-visible proxy-deny observation (`-31999` / `assay-proxy`); v0 remains the historical profile | [mcp-upstream-proxy-enforcement.md](mcp-upstream-proxy-enforcement.md) |
| `assay.tool_decision_surface.v0` | per-call: server, classified action + projected target, decision, response, redaction, correlation basis | [tool-decision-surface.md](tool-decision-surface.md) |
| `assay.declared_tool_surface.v0` | declared/allowed privileged actions, for observed-vs-declared review | [declared-tool-surface.md](declared-tool-surface.md) |
| `assay.tool_decision_truth.v0` | experimental declared-vs-observed policy-decision carrier, digest, verdict, and pack-row primitive | [tool-decision-truth.md](tool-decision-truth.md) |
| `action.required_scope` (+ declared credentials) | the scope an action requires vs the alias's declared scope | [credential-scope.md](credential-scope.md) |
| `assay.provider_audit_record.v0` | an imported provider audit entry, bound to an observed call by digest recompute | [side-effect-receipt.md](side-effect-receipt.md) |
| `assay.mcp_manifest_observed.v0` | an observed MCP tool manifest as canonical digests, for coarse drift review against a declared baseline | [mcp-manifest-drift.md](mcp-manifest-drift.md) |

## Evidence ladder (side effects)

A tool returning success is the provider's assertion, not proof. Side-effect evidence is ranked, not
asserted as truth:

```
asserted            the tool response asserted success
observed_confirmed  a later successful read in the same run returned state consistent with the write on that target
audit_record_bound  an imported provider audit record's binding recomputes from committed bytes
                    AND binds this call
audit_record_verified   reserved: the imported record's signature/issuer is independently verified
```

The current producer does not emit `observed_confirmed`. A matching request alone cannot
establish [readback evidence](side-effect-receipt.md#readback-evidence).

A consumer may require a minimum level for a privileged action. Ranking the evidence is not the same
as proving the provider-side fact occurred.

## Credential-scope semantics

`action.required_scope` is Assay's static, deterministic claim of what an action needs. It is compared
against the scopes an operator declares for the credential alias the call used, through a small
scope-coverage lattice (coverage, not set membership). Outcomes: sufficient, overbroad (covers via a
broader/admin scope), insufficient, or unknown. Declared scopes are operator metadata, not
provider-verified grants; there is no token introspection.

## Non-claims (the boundaries that hold across all of the above)

- a classified tool call is observed, not proof the provider performed or persisted the action;
- `audit_record_bound` proves a binding recompute over committed bytes, not provider truth and not
  the authenticity of the imported record beyond any signature it carries;
- `observed_confirmed` is same-run readback evidence, not provider verification;
- credential overbreadth is a recommendation signal, not a population claim and not a provider grant;
- manifest drift is canonical-digest evidence, not maliciousness evidence;
- raw secrets, tokens, and key material are never stored; sensitive identifiers are hashed under
  per-field domains; an unknown or incomplete observation is inconclusive, never read as clean.

## Status: shipped, experiment-only, parked

**Shipped (releasable):** the tool-decision surface and rule-based classifiers; the
declared-vs-observed gate; credential-scope evidence; the side-effect receipt spec and the consumer
that ranks the side-effect ladder (`asserted` / `observed_confirmed` / `audit_record_bound`); and the
MCP tool-manifest **coarse** drift path — a producer that builds `assay.mcp_manifest_observed.v0` from
observed tool definitions and a consumer that reviews a supplied artifact against a declared
manifest-digest baseline, resolving a mismatch to `pending_tool_manifest_review`; and (assay v3.23.0)
the **MCP upstream manifest-observation proxy mode**, which observes a live upstream `tools/list` and
emits that artifact with honest completeness, while never executing tools through the proxy (see
[mcp-upstream-proxy-mode.md](mcp-upstream-proxy-mode.md)); and (assay v3.24.0, P61e) the **enforcing
`tools/call` proxy** (`assay-mcp-server proxy-enforce`), an explicit opt-in mode that decides each
privileged `tools/call` before forwarding through fail-closed caller-allowance, credential-scope, and
manifest-drift gates and emits the per-call `assay.enforcement_decision.v0` record, joined by the
`assay.manifest_establish.v0` establish journey (v3.25.0) and the opt-in
deny observation (introduced as `assay.denied_call_observation.v0` in v3.33.0; current
emission is `assay.denied_call_observation.v1` with Assay deny code `-31999`, verified with
`--profile-version v1`; the verifier default stays v0); spec:
[mcp-upstream-proxy-enforcement.md](mcp-upstream-proxy-enforcement.md), runnable end to end in
[examples/privileged-action-gate](../../examples/privileged-action-gate/).

**Experiment-only (characterized, not a shipped feature):** the credential-overbreadth distribution
(the scope lattice is a static model, not a provider-verified taxonomy); MCP tool lifecycle; the
tool-decision truth-layer primitives and conformance vectors; and an OTel log-based event
projection.

**Parked (needs a separate design before any code):** granular per-tool manifest drift. (The
enforcing `tools/call` proxy previously listed here shipped as `proxy-enforce` in assay v3.24.0; see
the shipped list above.)

The load-bearing boundary for the manifest line: **live upstream observation was not a small wiring
step.** `assay-mcp-server` terminates the protocol and serves its own tools, so observing an upstream
manifest on the wire needed a dedicated mode, delivered in v3.23.0 as the opt-in
[manifest-observation proxy](mcp-upstream-proxy-mode.md) (it forwards a tiny allowlist, observes
`tools/list` with honest completeness, and never forwards `tools/call`). The artifact/file-based path
remains for supplied artifacts, and the producer is still not wired to the server's own served tools —
they are not an observed upstream manifest. See [mcp-manifest-drift.md](mcp-manifest-drift.md) for the
topology finding that led here.

## Reproduction register for privileged-mcp-action/v0

Hippoley tested the SpatialRuntime Python verifier against two versions of the v0 corpus.
Both runs used [the same verifier file][verifier], even though the implementation commits
differ. Candidate.5 retains all 14 original bundles byte for byte and adds two cases.
The corpus links below point to the exact manifests and their SHA-256 digests.

| Date | Corpus | Method | Result | Published evidence |
| --- | --- | --- | --- | --- |
| 9 Oct 2026 | [Candidate.4][c4] | Released inputs-only pack, Assay scorer, `other_disclosed` | 14/14 matched | [Scorer summary][summary] · [Implementation report][method] |
| 17 Dec 2026 | [Candidate.5][c5] | Source bundles, local comparison after freezing verifier output | 16/16 matched | [Method][run] · [Output hashes][freeze] · [Comparison][comparison] |

**What the two added cases test.** A denial observation can carry the [wrong origin][origin]
or the [wrong code][code]. In both reports the bundle is valid and the producer's policy
decision is recorded. Neither marker establishes that the caller saw the denial.
The verifier returns `incomplete` for `caller_visible_denial` in both cases.

**How to check the records.** For [Candidate.4][report4], the first workflow
[stopped before the verifier ran][failure]. The [successful run][success] used the
[compatible scorer][scorer]. Its report identifies implementation [009de9e][verifier].
For [Candidate.5][report5], match each manifest ID to its report and each bundle
filename to its entry in the output ledger. Check the bundle and stdout hashes, then
compare `bundle_integrity`, `verdict` and `claims` with the expected fields, including
which fields are absent. For `bad-101` the comparison stops at the integrity failure.
This run used [implementation 3f1ad35][verifier5] and did not test the release archive.

**Limits.** Hippoley disclosed AI assistance and prior access to the generator and
expected outcomes. Freezing output before comparison preserves the reported answers.
It cannot undo prior exposure. Both results establish agreement on the cases tested.
The [invitation for an independent implementation from the specification][invite]
remains open. See [the corpus limits][limits] for rules these cases cannot distinguish.

[c4]: https://github.com/Rul1an/assay/blob/0c055ead5a2661569d544df4a0df40df90b98e18/conformance/privileged-mcp-action-v0/MANIFEST.json
[c5]: https://github.com/Rul1an/assay/blob/bf83f96eaf57acecd150b5e2d27b3f6ba4e37af4/conformance/privileged-mcp-action-v0/MANIFEST.json
[verifier]: https://github.com/hippoley/SpatialRuntime/blob/009de9eccc2ec6cdfe14c75432941fdf9eb1522c/interop/assay-privileged-mcp-action-v0/verifier.py
[verifier5]: https://github.com/hippoley/SpatialRuntime/blob/3f1ad351bb4b12f2cff6a3943e2e7f61e0e78650/interop/assay-privileged-mcp-action-v0/verifier.py
[summary]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-10-09.summary.json
[method]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/IMPLEMENTATION-REPORT.md
[run]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-12-17-candidate5-source/README.md
[freeze]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-12-17-candidate5-source/reports/frozen.json
[comparison]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-12-17-candidate5-source/reports/comparison.json
[origin]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-12-17-candidate5-source/reports/ok-006-deny-observation-wrong-origin-inert.json
[code]: https://github.com/hippoley/SpatialRuntime/blob/41ce6a3cff811171119154be497500d5e697c6fb/interop/assay-privileged-mcp-action-v0/runs/2026-12-17-candidate5-source/reports/ok-007-deny-observation-wrong-code-inert.json
[report4]: https://github.com/Rul1an/assay/issues/1840#issuecomment-6072388850
[report5]: https://github.com/Rul1an/assay/issues/1840#issuecomment-7793549567
[failure]: https://github.com/Rul1an/assay/issues/1840#issuecomment-6072359416
[success]: https://github.com/hippoley/SpatialRuntime/actions/runs/37869812018
[scorer]: https://github.com/Rul1an/assay/tree/2c692088d794345235809b038d729e589e339c3d/.github/actions/privileged-mcp-action-conformance
[invite]: https://github.com/Rul1an/assay/issues/1840
[limits]: https://github.com/Rul1an/assay/blob/bf83f96eaf57acecd150b5e2d27b3f6ba4e37af4/conformance/privileged-mcp-action-v0/ERRATA.md
