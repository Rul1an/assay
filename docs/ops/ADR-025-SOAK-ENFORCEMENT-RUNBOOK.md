# ADR-025 Soak Enforcement Runbook (Step4C)

## Purpose
Operate release-lane soak enforcement safely and reproducibly, without impacting PR lanes.

## Scope
- Applies to `.github/workflows/release.yml` only.
- Does not change PR required checks.
- Nightly readiness generation remains informational.

## Enforcement flow
1. Release selects the newest `adr025-nightly-evidence.yml` run on `main` and requires it to be complete.
2. Downloads artifact `adr025-nightly-readiness`.
3. Requires `input/readiness/nightly_readiness.json` to exist.
4. Runs `scripts/ci/adr025-soak-enforce.sh` against:
   - `schemas/soak_readiness_policy_v1.json`
   - downloaded readiness JSON

## Classifier 2

The synthetic seed-1 negative control supplies the closure fixture only. Its expected
five failures are checked separately. For release readiness each measured job runs
50 pairs of offline CLI verifications against the committed valid and tampered
bundles. A trial records the two exit codes and elapsed milliseconds. The expected
codes are 0 and 2, with an integrity hash rejection required for the second bundle.
This measures this verifier scenario only.

The newest 20 main runs include unsuccessful workflows. Each report must match the
run ID, attempt and commit. The collector reads the actual job conclusion. Missing
reports remain unknown unless the job failed. Unexpected verification outcomes count
as contract failures. Job failures without a verification mismatch count as infrastructure
failures. Measurement artifacts are retained for 30 days. Release recomputes the summary
and compares the window with the current main history. A newer run during release
requires another check.

Legacy summaries lack measurements and cannot be promoted. During migration with a
full 20-run history, at least 19 successful measured runs are needed if the remainder
are unknown. Keep the 5% unknown limit. Run the full workflow on main for fresh data.
Rerunning the same run ID does not increase the sample count.

## Exit contract
- `0`: pass (release can continue)
- `1`: policy fail (threshold violation)
- `2`: measurement/contract fail (missing artifact/json, parse error, classifier mismatch, insufficient window)

## Fail-closed behavior
Any non-zero result from enforcement blocks release publishing in release lane.

## Policy invariants (v1)
- classifier lock: readiness `classifier_version` must equal policy `classifier_version`.
- minimum window: at least 14 validated reports including the latest measurement.
- thresholds:
  - success_rate >= 0.90
  - contract_fail_rate <= 0.05
  - infra_fail_rate <= 0.01
  - unknown_rate <= 0.05

## Operator triage
When release blocks:
1. Inspect release logs for enforcement step output.
2. Identify failure class:
   - policy fail (`exit 1`) -> readiness below thresholds
   - measurement/contract fail (`exit 2`) -> artifact/schema/window/classifier issue
3. Confirm latest readiness artifact exists and is valid.
4. Re-run readiness workflow manually if needed (`workflow_dispatch`) and retry release.

## Break-glass (controlled)
- Allowed only by release owner.
- Must be explicit, auditable, and temporary.
- No silent bypass in PR lanes.
- Any break-glass action requires:
  - reason logged in release run notes/comment
  - follow-up issue to restore normal enforcement if disabled

## Evidence to capture in incidents
- release workflow run URL
- readiness workflow run URL used by enforcement
- enforcement script output and exit code
- policy version and classifier version values
