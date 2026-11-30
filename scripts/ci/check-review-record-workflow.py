#!/usr/bin/env python3
"""Structural contract for the non-required exact-head review-record workflow."""
from __future__ import annotations

import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "conformance/tests"))

from test_completion_scope import (  # noqa: E402
    _active_run_lines,
    _direct_mapping,
    _ordered_job_steps,
    named_job,
)

WORKFLOW = REPO / ".github/workflows/review-record-check.yml"
CI_WORKFLOW = REPO / ".github/workflows/ci.yml"
HOST_WORKFLOW = REPO / ".github/workflows/host-capability-check.yml"
CHECKOUT_ACTION = "actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09"
ROOT_STEP = "Verify review-record workflow contract"
ROOT_SCRIPT = (
    "set -euo pipefail",
    "python3 scripts/ci/check-review-record-workflow.py",
)


def _mapping_block(text: str, key: str, indent: int) -> str:
    prefix = " " * indent + key + ":"
    lines = text.splitlines(keepends=True)
    starts = [i for i, line in enumerate(lines) if line.rstrip("\r\n") == prefix]
    if len(starts) != 1:
        raise AssertionError(
            f"expected one {key!r} mapping at indent {indent}, found {len(starts)}")
    start = starts[0]
    end = start + 1
    while end < len(lines):
        raw = lines[end]
        if raw.strip() and len(raw) - len(raw.lstrip(" ")) <= indent:
            break
        end += 1
    return "".join(lines[start:end])


def _top_level_keys(text: str) -> frozenset[str]:
    keys: list[str] = []
    for raw in text.splitlines():
        if not raw or raw.startswith("#") or raw.startswith(" "):
            continue
        if ":" not in raw:
            raise AssertionError(f"unrecognized top-level workflow line: {raw!r}")
        keys.append(raw.split(":", 1)[0])
    if len(keys) != len(set(keys)):
        raise AssertionError("duplicate top-level workflow key")
    return frozenset(keys)


def _step_name(step: str) -> str:
    entries = _direct_mapping(step)
    return _value(entries.get("name", ""))


def _value(raw: str) -> str:
    """Return the exact scalar spelling, excluding a supported inline comment."""
    return raw.split(" #", 1)[0].strip()


def _exact_run_step(step: str, name: str, script: tuple[str, ...]) -> None:
    entries = _direct_mapping(step)
    if frozenset(entries) != frozenset({"name", "shell", "run"}):
        raise AssertionError(f"{name} step keys drifted: {sorted(entries)}")
    if _value(entries["name"]) != name or _value(entries["shell"]) != "bash":
        raise AssertionError(f"{name} name/shell drifted")
    if tuple(_active_run_lines(step)) != script:
        raise AssertionError(f"{name} script drifted")


def _workflow_problems(text: str) -> list[str]:
    try:
        if _top_level_keys(text) != frozenset({"name", "on", "permissions", "jobs"}):
            raise AssertionError("workflow top-level keys drifted")

        trigger = _mapping_block(text, "on", 0)
        trigger_entries = _direct_mapping(trigger)
        if frozenset(trigger_entries) != frozenset({"pull_request"}):
            raise AssertionError("only pull_request may trigger this workflow")
        pull = _mapping_block(trigger, "pull_request", 2)
        pull_entries = _direct_mapping(pull)
        expected_types = "[opened, reopened, synchronize, ready_for_review]"
        if frozenset(pull_entries) != frozenset({"types"}) or _value(
            pull_entries.get("types", "")
        ) != expected_types:
            raise AssertionError("pull_request types differ or a path filter was added")

        permissions = _direct_mapping(_mapping_block(text, "permissions", 0))
        if {key: _value(value) for key, value in permissions.items()} != {
            "contents": "read", "pull-requests": "read"
        }:
            raise AssertionError("workflow permissions must be read-only and exact")

        jobs = _direct_mapping(_mapping_block(text, "jobs", 0))
        if frozenset(jobs) != frozenset({"check"}):
            raise AssertionError("workflow must expose exactly one job")
        job = named_job(text, "check")
        job_entries = _direct_mapping(job)
        if frozenset(job_entries) != frozenset({
            "name", "runs-on", "timeout-minutes", "steps"
        }):
            raise AssertionError(f"check job keys drifted: {sorted(job_entries)}")
        expected_job = {
            "name": "review-record-check", "runs-on": "ubuntu-24.04", "timeout-minutes": "5"
        }
        for key, expected in expected_job.items():
            if _value(job_entries[key]) != expected:
                raise AssertionError(f"check job {key} drifted")

        steps = _ordered_job_steps(text, "check")
        if len(steps) != 4:
            raise AssertionError(f"expected four steps, found {len(steps)}")

        checkout = _direct_mapping(steps[0])
        if frozenset(checkout) != frozenset({"name", "uses", "with"}):
            raise AssertionError("trusted checkout keys drifted")
        if _value(checkout["name"]) != "Check out trusted base":
            raise AssertionError("trusted checkout must be first")
        if _value(checkout["uses"]) != CHECKOUT_ACTION:
            raise AssertionError("checkout action SHA drifted")
        with_entries = _direct_mapping(_mapping_block(steps[0], "with", 8))
        if {key: _value(value) for key, value in with_entries.items()} != {
            "ref": "${{ github.event.pull_request.base.sha }}",
            "persist-credentials": "false",
        }:
            raise AssertionError("checkout must use the trusted base without credentials")

        _exact_run_step(steps[1], "Witness trusted base", (
            "set -euo pipefail",
            'test "$(git rev-parse HEAD)" = "${{ github.event.pull_request.base.sha }}"',
        ))

        self_test = _direct_mapping(steps[2])
        if frozenset(self_test) != frozenset({"name", "shell", "run"}):
            raise AssertionError("checker self-test step keys drifted")
        if (_value(self_test["name"]), _value(self_test["shell"]),
                _value(self_test["run"])) != (
            "Checker self-test", "bash",
            "python3 scripts/ci/assay_review_record_check.py --self-test",
        ):
            raise AssertionError("checker self-test invocation drifted")

        live = _direct_mapping(steps[3])
        if frozenset(live) != frozenset({"name", "shell", "env", "run"}):
            raise AssertionError("live checker step keys drifted")
        if _value(live["name"]) != "Check exact-head review record" or _value(
            live["shell"]
        ) != "bash":
            raise AssertionError("live checker name/shell drifted")
        env = _direct_mapping(_mapping_block(steps[3], "env", 8))
        if {key: _value(value) for key, value in env.items()} != {
            "GITHUB_TOKEN": "${{ github.token }}",
            "GITHUB_REPOSITORY": "${{ github.repository }}",
            "PR_NUMBER": "${{ github.event.pull_request.number }}",
        }:
            raise AssertionError("live checker environment drifted")
        if tuple(_active_run_lines(steps[3])) != (
            "set -euo pipefail",
            'python3 scripts/ci/assay_review_record_check.py --pr "$PR_NUMBER"',
        ):
            raise AssertionError("live checker invocation drifted")
    except (AssertionError, KeyError) as exc:
        return [str(exc).strip() or "review-record workflow contract failed"]
    return []


def _root_problems(text: str, *, job_name: str, predecessor: str, label: str) -> list[str]:
    try:
        steps = _ordered_job_steps(text, job_name)
        names = [_step_name(step) for step in steps]
        if names.count(ROOT_STEP) != 1 or names.count(predecessor) != 1:
            raise AssertionError(f"{label} root callsite missing or duplicated")
        index = names.index(ROOT_STEP)
        if index == 0 or names[index - 1] != predecessor:
            raise AssertionError(f"{label} root must immediately follow {predecessor}")
        _exact_run_step(steps[index], ROOT_STEP, ROOT_SCRIPT)
    except (AssertionError, KeyError) as exc:
        return [str(exc).strip() or f"{label} required-root contract failed"]
    return []


HOST_BASE = ".trusted-base"
HOST_BASE_SHA = "${{ steps.trusted-base.outputs.sha }}"
HOST_CHECKER = f"{HOST_BASE}/scripts/ci/assay_host_capability_check.py"
HOST_RESOLVE_ENV = {
    "EVENT_BASE_SHA": "${{ github.event.pull_request.base.sha }}",
    "GITHUB_TOKEN": "${{ secrets.GITHUB_TOKEN }}",
    "PR_NUMBER": "${{ github.event_name == 'workflow_dispatch' && inputs.pr_number"
                 " || github.event.pull_request.number }}",
}
HOST_RESOLVE_SCRIPT = (
    "set -euo pipefail",
    'base="$EVENT_BASE_SHA"',
    'if [[ -z "$base" ]]; then',
    'base="$(gh api "repos/${GITHUB_REPOSITORY}/pulls/${PR_NUMBER}" --jq \'.base.sha\')"',
    "fi",
    'if [[ ! "$base" =~ ^[0-9a-f]{40}$ ]]; then',
    'echo "no trusted base for PR #${PR_NUMBER}: \'${base}\'" >&2',
    "exit 2",
    "fi",
    'echo "sha=$base" >> "$GITHUB_OUTPUT"',
)


HOST_VALIDATE_ENV = {
    "EXPECTED_HEAD_SHA": "${{ inputs.expected_head_sha }}",
    "GITHUB_TOKEN": "${{ secrets.GITHUB_TOKEN }}",
    "PR_NUMBER": "${{ github.event_name == 'workflow_dispatch' && inputs.pr_number"
                 " || github.event.pull_request.number }}",
}
HOST_VALIDATE_SCRIPT = (
    "set -euo pipefail",
    'if [[ -n "$EXPECTED_HEAD_SHA" ]]; then',
    'if [[ "$GITHUB_SHA" != "$EXPECTED_HEAD_SHA" ]]; then',
    'echo "dispatched host-capability head ${GITHUB_SHA} does not match expected'
    ' ${EXPECTED_HEAD_SHA}" >&2',
    "exit 2",
    "fi",
    'pr_head="$(gh api "repos/${GITHUB_REPOSITORY}/pulls/${PR_NUMBER}" --jq \'.head.sha\')"',
    'if [[ "$pr_head" != "$EXPECTED_HEAD_SHA" ]]; then',
    'echo "PR #${PR_NUMBER} moved from ${EXPECTED_HEAD_SHA} to ${pr_head}" >&2',
    "exit 2",
    "fi",
    "fi",
    f'python3 {HOST_CHECKER} --pr "$PR_NUMBER"',
)


def _host_trusted_base_problems(text: str) -> list[str]:
    """The host-capability gatekeeper runs from the PR's base, never from the PR it judges.

    The workspace stays the PR checkout on purpose: the two contract steps after it read the
    PR's own `ci.yml` and workflow files, which a base checkout would replace with main's.
    """
    try:
        # Job keys exactly: a job-level `continue-on-error`, `if` or `strategy` could swallow a
        # failed proof as surely as one on the step.
        job_keys = frozenset(_direct_mapping(named_job(text, "check")))
        if job_keys != frozenset({"name", "runs-on", "timeout-minutes", "steps"}):
            raise AssertionError(f"host-capability check job keys drifted: {sorted(job_keys)}")
        jobs = frozenset(_direct_mapping(_mapping_block(text, "jobs", 0)))
        if jobs != frozenset({"check"}):
            raise AssertionError(f"host-capability workflow must expose exactly one job: {sorted(jobs)}")
        # Every mention of the checker anywhere in the file, whatever the run style (one-line,
        # `|`, `>`, `|-`), must be the trusted-base path. Over-approximate on purpose: a comment
        # naming another path is refused too, which can only be a false red.
        for match in re.finditer(r"(\S*)assay_host_capability_check\.py", text):
            if match.group(1) != f"{HOST_BASE}/scripts/ci/":
                raise AssertionError(
                    f"host-capability workflow names a checker outside {HOST_BASE}: "
                    f"{match.group(0)!r}")
        steps = _ordered_job_steps(text, "check")
        names = [_step_name(step) for step in steps]
        order = ["Resolve trusted base", "Check out trusted base", "Witness trusted base",
                 "Checker self-test", "Validate host-capability proof"]
        for name in order:
            if names.count(name) != 1:
                raise AssertionError(f"host-capability step {name!r} missing or duplicated")
        at = [names.index(name) for name in order]
        if at != sorted(at) or at[-1] - at[0] != len(order) - 1:
            raise AssertionError("host-capability trusted-base steps must run in order, together")

        resolve = steps[at[0]]
        entries = _direct_mapping(resolve)
        if frozenset(entries) != frozenset({"name", "id", "shell", "env", "run"}):
            raise AssertionError(f"Resolve trusted base keys drifted: {sorted(entries)}")
        if _value(entries["id"]) != "trusted-base" or _value(entries["shell"]) != "bash":
            raise AssertionError("Resolve trusted base id/shell drifted")
        env = _direct_mapping(_mapping_block(resolve, "env", 8))
        if {key: _value(value) for key, value in env.items()} != HOST_RESOLVE_ENV:
            raise AssertionError("Resolve trusted base environment drifted")
        if tuple(_active_run_lines(resolve)) != HOST_RESOLVE_SCRIPT:
            raise AssertionError("Resolve trusted base script drifted")

        checkout = _direct_mapping(steps[at[1]])
        if frozenset(checkout) != frozenset({"name", "uses", "with"}):
            raise AssertionError("host trusted checkout keys drifted")
        if _value(checkout["uses"]) != CHECKOUT_ACTION:
            raise AssertionError("host trusted checkout action SHA drifted")
        with_entries = _direct_mapping(_mapping_block(steps[at[1]], "with", 8))
        if {key: _value(value) for key, value in with_entries.items()} != {
            "ref": HOST_BASE_SHA, "path": HOST_BASE, "persist-credentials": "false",
        }:
            raise AssertionError("host checkout must take the resolved base, apart, without credentials")

        _exact_run_step(steps[at[2]], "Witness trusted base", (
            "set -euo pipefail",
            f'test "$(git -C {HOST_BASE} rev-parse HEAD)" = "{HOST_BASE_SHA}"',
        ))
        self_test = _direct_mapping(steps[at[3]])
        if frozenset(self_test) != frozenset({"name", "shell", "run"}) or (
            _value(self_test["shell"]), _value(self_test["run"])
        ) != ("bash", f"python3 {HOST_CHECKER} --self-test"):
            raise AssertionError("host checker self-test must run the base checker")
        # The judging step is pinned whole: keys, environment and every run line. A run-line pin
        # alone let `if: false` or `continue-on-error: true` on this step pass (review finding
        # F005-VALIDATE-NEUTRALIZE).
        validate = steps[at[4]]
        entries = _direct_mapping(validate)
        if frozenset(entries) != frozenset({"name", "shell", "env", "run"}):
            raise AssertionError(f"host-capability proof step keys drifted: {sorted(entries)}")
        if _value(entries["shell"]) != "bash":
            raise AssertionError("host-capability proof shell drifted")
        env = _direct_mapping(_mapping_block(validate, "env", 8))
        if {key: _value(value) for key, value in env.items()} != HOST_VALIDATE_ENV:
            raise AssertionError("host-capability proof environment drifted")
        if tuple(_active_run_lines(validate)) != HOST_VALIDATE_SCRIPT:
            raise AssertionError("host-capability proof must be judged by the base checker, as pinned")
    except (AssertionError, KeyError) as exc:
        return [str(exc).strip() or "host-capability trusted-base contract failed"]
    return []


def contract_problems(workflow: str, ci: str, host: str) -> list[str]:
    return (
        _workflow_problems(workflow)
        + _host_trusted_base_problems(host)
        + _root_problems(
            host, job_name="check",
            predecessor="Verify required CI aggregator scheduling", label="host-capability")
        + _root_problems(
            ci, job_name="ci",
            predecessor="Verify this gate waits on every gating job", label="CI aggregator")
    )


def main() -> int:
    if len(sys.argv) != 1:
        print("FAIL: this checker accepts no arguments", file=sys.stderr)
        return 2
    problems = contract_problems(
        WORKFLOW.read_text(encoding="utf-8"),
        CI_WORKFLOW.read_text(encoding="utf-8"),
        HOST_WORKFLOW.read_text(encoding="utf-8"),
    )
    if problems:
        for problem in problems:
            print(f"FAIL: {problem}", file=sys.stderr)
        return 1
    print("ok   review-record workflow contract")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
