#!/usr/bin/env python3
"""Explicit --completion-scope contract. Does not redefine global complete.

    python3 -W error::ResourceWarning conformance/tests/test_completion_scope.py

Default --require-complete still exits 3 when global complete is false.
--completion-scope required is only valid with --require-complete and exits 3
on required_complete, not by mapping 3 to 0.
"""

from __future__ import annotations

import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import registry  # noqa: E402
import run_all  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
CI_YML = REPO / ".github/workflows/ci.yml"
STANDALONE = REPO / ".github/workflows/conformance-inventory.yml"
PLAIN_RUN_ALL = "python3 conformance/run_all.py"
GATED_REQUIRED_RUN_ALL = (
    "python3 conformance/run_all.py --with-cargo --require-complete --completion-scope required"
)
GATED_LINUX_JOB = "test"
GATED_LINUX_STEP = "Conformance required cargo lanes (Linux)"
GATED_LINUX_PREDECESSOR = "Test Workspace (Linux)"
GATED_LINUX_IF = "runner.os == 'Linux'"
GATED_LINUX_RUN_SCRIPT = (
    "set -euo pipefail",
    GATED_REQUIRED_RUN_ALL,
)
REVISION_WITNESS = 'test "$(git rev-parse HEAD)" = "$GITHUB_SHA"'
CONFORMANCE_YML = REPO / ".github/workflows/privileged-mcp-action-conformance.yml"
COMBINED_UNITTEST = (
    "          python3 -m unittest \\\n"
    "            conformance/privileged-mcp-action-v0/tests/test_activation_kit.py \\\n"
    "            conformance/privileged-mcp-action-v0/tests/test_oci_candidate_executor.py"
)
INVENTORY_RUN_SCRIPT = (
    "set -euo pipefail",
    REVISION_WITNESS,
    "python3 conformance/registry.py",
    "python3 conformance/implementations.py",
    "python3 -W error::ResourceWarning conformance/tests/test_implementations.py",
    "python3 -W error::ResourceWarning conformance/tests/test_pma_v0_registration.py",
    "python3 -W error::ResourceWarning conformance/tests/test_registry.py",
    "python3 -W error::ResourceWarning conformance/tests/test_bounded_run.py",
    "python3 -W error::ResourceWarning conformance/tests/test_run_all.py",
    "python3 -W error::ResourceWarning conformance/tests/test_completion_scope.py",
    "python3 -W error::ResourceWarning conformance/tests/test_published_rows.py",
    PLAIN_RUN_ALL,
)
HARDENING_RUN_SCRIPT = (
    "set -euo pipefail",
    "bash scripts/ci/test-check-assay-release-pin.sh",
    "bash scripts/ci/test-check-assay-action-pin.sh",
    "bash scripts/ci/check-assay-action-consumer-live.sh",
    "bash scripts/ci/test-release-pin-drift-contract.sh",
    "bash scripts/ci/test-cargo-audit-with-isolated-db.sh",
    "bash scripts/ci/test-cancel-superseded-ci-runs.sh",
    "bash scripts/ci/test-cargo-plugin-versions-contract.sh",
    "bash scripts/ci/test-check-release-source-binding.sh",
    "bash scripts/ci/test-ci-gate-expectations.sh",
    "bash scripts/ci/test-ci-gate-inputs-contract.sh --self-test",
    "bash scripts/ci/test-ci-gate-inputs-contract.sh",
    "bash scripts/ci/test-ci-hardening-b1.sh",
    "bash scripts/ci/test-ci-job-timeouts-contract.sh --self-test",
    "bash scripts/ci/test-classify-lightweight-changes.sh",
    "bash scripts/ci/test-closed-reader-count-contract.sh --self-test",
    "bash scripts/ci/test-closed-reader-count-contract.sh",
    "bash scripts/ci/test-deps-security-toolchain-contract.sh",
    "bash scripts/ci/test-fuzz-lock-required-gate.sh",
    "bash scripts/ci/test-host-capability-proof-contract.sh --self-test",
    "bash scripts/ci/test-osv-cargo-lock-gate.sh",
    "bash scripts/ci/test-osv-scanner-scheduled-contract.sh",
    "bash scripts/ci/test-deny-sources-contract.sh --static",
    "bash scripts/ci/test-perf-pr-credential-boundary-contract.sh --self-test",
    "bash scripts/ci/test-codeql-upload-sarif-lockstep.sh",
    "bash scripts/ci/test-mcp-preflight-windows-contract.sh",
    "bash scripts/ci/install-released-assay.sh --self-test",
    "bash scripts/ci/test-reader-comparison-contract.sh --self-test",
    "bash scripts/ci/test-reader-comparison-contract.sh",
    "bash scripts/ci/test-release-build-pins-contract.sh --self-test",
    "bash scripts/ci/test-setup-rust-composite-contract.sh",
    "bash scripts/ci/test-structurizr-export-docker.sh",
    "bash scripts/ci/test-workflow-job-hygiene-contract.sh",
    "python3 scripts/ci/check-conformance-inventory-callsite.py",
    "python3 scripts/ci/check-precommit-required-callsite.py --self-test",
    "python3 scripts/ci/check-precommit-required-callsite.py",
    "python3 scripts/ci/closed_reader_count.py --self-test",
    "python3 scripts/ci/test-conformance-inventory-callsite.py",
    "python3 scripts/ci/test_aee_seal_mutation_ci_route.py",
)
FINALE_RUN_SCRIPT = (
    "set -euo pipefail",
    "python3 scripts/ci/check-ci-gate-coverage.py",
    "python3 scripts/ci/check-conformance-inventory-callsite.py",
)
ACTIVATION_KIT_RUN_SCRIPT = (
    "set -euo pipefail",
    REVISION_WITNESS,
    *(line.strip() for line in COMBINED_UNITTEST.splitlines()),
)
HARD_RUN_CONTRACTS = {
    ("scope", "Conformance inventory"): (
        frozenset({"name", "runs-on", "timeout-minutes", "permissions",
                   "outputs", "steps"}),
        frozenset({"name", "shell", "run"}),
        INVENTORY_RUN_SCRIPT,
        frozenset({"name", "on", "permissions", "env", "jobs"}),
        frozenset({"ASSAY_PUBLIC_MSRV"}),
    ),
    ("activation-kit", "Run activation-kit contract tests"): (
        frozenset({"timeout-minutes", "runs-on", "steps"}),
        frozenset({"name", "shell", "run"}),
        ACTIVATION_KIT_RUN_SCRIPT,
        frozenset({"name", "on", "permissions", "concurrency", "jobs"}),
        frozenset(),
    ),
    ("ci", "Verify CI hardening contracts"): (
        frozenset({"name", "runs-on", "timeout-minutes", "if", "needs",
                   "permissions", "steps"}),
        frozenset({"name", "shell", "env", "run"}),
        HARDENING_RUN_SCRIPT,
        frozenset({"name", "on", "permissions", "env", "jobs"}),
        frozenset({"ASSAY_PUBLIC_MSRV"}),
    ),
    ("ci", "Verify this gate waits on every gating job"): (
        frozenset({"name", "runs-on", "timeout-minutes", "if", "needs",
                   "permissions", "steps"}),
        frozenset({"name", "shell", "run"}),
        FINALE_RUN_SCRIPT,
        frozenset({"name", "on", "permissions", "env", "jobs"}),
        frozenset({"ASSAY_PUBLIC_MSRV"}),
    ),
}
# Job values a hard-run contract pins exactly, beyond which keys may appear. ci.yml's own job
# timeouts are pinned by scripts/ci/test-ci-job-timeouts-contract.sh; this one is not in ci.yml.
HARD_RUN_JOB_VALUES = {
    ("activation-kit", "Run activation-kit contract tests"): {"timeout-minutes": "30"},
}
CHECKOUT_REF = "actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09"
SETUP_PYTHON_REF = (
    "actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1")
# The trusted prefix prevents earlier steps from changing runner state before the
# hard call. Pins constrain workflow inputs; they do not attest the runner platform
# or the implementation and behavior of GitHub-hosted actions.
TRUSTED_PREFIX_CONTRACTS = {
    ("scope", "Conformance inventory"): (
        (frozenset({"uses", "with"}),
         {"uses": CHECKOUT_REF},
         {"persist-credentials": "false", "fetch-depth": "0"}),
        (frozenset({"uses", "with"}),
         {"uses": SETUP_PYTHON_REF},
         {"python-version": "3.12"}),
    ),
    ("activation-kit", "Run activation-kit contract tests"): (
        (frozenset({"name", "uses", "with"}),
         {"name": "Check out source", "uses": CHECKOUT_REF},
         {"fetch-depth": "0", "persist-credentials": "false"}),
        (frozenset({"name", "uses", "with"}),
         {"name": "Set up Python", "uses": SETUP_PYTHON_REF},
         {"python-version": "3.13.8"}),
    ),
    ("ci", "Verify CI hardening contracts"): (
        (frozenset({"uses", "with"}),
         {"uses": CHECKOUT_REF},
         {"persist-credentials": "false"}),
        (frozenset({"uses", "with"}),
         {"uses": SETUP_PYTHON_REF},
         {"python-version": "3.12"}),
    ),
}
ACTIVATION_KIT = (
    REPO / "conformance/privileged-mcp-action-v0/tests/test_activation_kit.py"
)
HARD_RUN_ENV_CONTRACTS = {
    ("ci", "Verify CI hardening contracts"): {
        "GH_TOKEN": "${{ github.token }}",
    },
}
REQUIRED_AGGREGATOR_JOB = "ci"
REQUIRED_AGGREGATOR_IF = "always()"
HOST_SCHEDULE_JOB = "check"
HOST_SCHEDULE_STEP = "Verify required CI aggregator scheduling"
HOST_SCHEDULE_RUN_SCRIPT = (
    "set -euo pipefail",
    "python3 scripts/ci/check-conformance-inventory-callsite.py --required-aggregator-schedule",
)
HOST_FORBIDDEN_JOB_KEYS = frozenset({"if", "needs"})


def _indentation_bounded_block(
        lines: list[str], start: int, block_indent: int) -> str:
    end = start + 1
    while end < len(lines):
        line = lines[end]
        if line.strip():
            indent = len(line) - len(line.lstrip(" "))
            if indent <= block_indent:
                break
        end += 1
    return "".join(lines[start:end])


def named_job(text: str, name: str) -> str:
    lines = text.splitlines(keepends=True)
    marker = re.compile(rf"^  {re.escape(name)}:\s*$")
    matches = [
        (i, marker.fullmatch(line.rstrip("\r\n")))
        for i, line in enumerate(lines)
    ]
    matches = [(i, match) for i, match in matches if match is not None]
    if len(matches) != 1:
        raise AssertionError(f"expected one {name!r} job, found {len(matches)}")
    return _indentation_bounded_block(lines, matches[0][0], 2)


def named_step(text: str, job_name: str, step_name: str) -> str:
    lines = named_job(text, job_name).splitlines(keepends=True)
    marker = re.compile(rf"^(?P<indent> +)- name: {re.escape(step_name)}\s*$")
    matches = [
        (i, marker.fullmatch(line.rstrip("\r\n")))
        for i, line in enumerate(lines)
    ]
    matches = [(i, match) for i, match in matches if match is not None]
    if len(matches) != 1:
        raise AssertionError(
            f"expected one {step_name!r} step in {job_name!r}, found {len(matches)}")
    start, match = matches[0]
    assert match is not None
    return _indentation_bounded_block(
        lines, start, len(match.group("indent")))


def _inventory_step(text: str) -> str:
    return named_step(text, "scope", "Conformance inventory")


def _active_run_lines(step: str) -> list[str]:
    raw_lines = step.splitlines()
    if not raw_lines:
        return []
    step_indent = len(raw_lines[0]) - len(raw_lines[0].lstrip(" "))
    run_indent = step_indent + 2
    run_indexes = [
        i for i, raw in enumerate(raw_lines)
        if raw == " " * run_indent + "run: |"
    ]
    if len(run_indexes) != 1:
        return []
    lines: list[str] = []
    for raw in raw_lines[run_indexes[0] + 1:]:
        stripped = raw.strip()
        indent = len(raw) - len(raw.lstrip(" "))
        if stripped and indent <= run_indent:
            break
        if not stripped or stripped.startswith("#"):
            continue
        lines.append(stripped)
    return lines


DIRECT_ENTRY_RE = re.compile(
    r"^(?:(?P<plain>[A-Za-z0-9_-]+)|'(?P<single>[A-Za-z0-9_-]+)'|"
    r'"(?P<double>[A-Za-z0-9_-]+)")\s*:(?P<value>.*)$')


def _direct_mapping(block: str) -> dict[str, str]:
    lines = block.splitlines()
    if not lines:
        raise AssertionError("empty mapping block")
    block_indent = len(lines[0]) - len(lines[0].lstrip(" "))
    sequence_item = lines[0][block_indent:].startswith("- ")
    direct_indent = block_indent + 2 if sequence_item else None
    if direct_indent is None:
        for line in lines[1:]:
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            direct_indent = len(line) - len(line.lstrip(" "))
            if direct_indent <= block_indent:
                raise AssertionError("mapping block has no indented entry")
            break
    if direct_indent is None:
        raise AssertionError("mapping block has no direct entries")

    entries: dict[str, str] = {}
    for index, line in enumerate(lines):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        if index == 0 and sequence_item:
            direct = line[indent + 2:]
        elif indent == direct_indent:
            direct = line[direct_indent:]
        elif block_indent < indent < direct_indent:
            raise AssertionError("inconsistent direct mapping indentation")
        else:
            continue
        match = DIRECT_ENTRY_RE.fullmatch(direct)
        if match is None:
            raise AssertionError(f"unrecognized direct mapping key syntax: {direct!r}")
        key = next(match.group(name) for name in ("plain", "single", "double")
                   if match.group(name) is not None)
        if key in entries:
            raise AssertionError(f"duplicate direct mapping key: {key}")
        entries[key] = match.group("value")
    return entries


def _ordered_job_steps(text: str, job_name: str) -> list[str]:
    lines = named_job(text, job_name).splitlines(keepends=True)
    job_indent = len(lines[0]) - len(lines[0].lstrip(" "))
    direct_indent = None
    steps_index = None
    for index, raw in enumerate(lines[1:], 1):
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if direct_indent is None:
            direct_indent = indent
        if indent != direct_indent:
            continue
        match = DIRECT_ENTRY_RE.fullmatch(raw[direct_indent:].rstrip("\r\n"))
        if match is None:
            raise AssertionError("unrecognized direct job key in steps parser")
        key = next(match.group(name) for name in ("plain", "single", "double")
                   if match.group(name) is not None)
        if key == "steps":
            if match.group("value").strip():
                raise AssertionError("job steps must use a block sequence")
            steps_index = index
            break
    if steps_index is None or direct_indent is None:
        raise AssertionError(f"{job_name} job has no direct steps block")

    end = steps_index + 1
    while end < len(lines):
        raw = lines[end]
        if raw.strip():
            indent = len(raw) - len(raw.lstrip(" "))
            if indent <= direct_indent:
                break
        end += 1
    step_indent = None
    starts: list[int] = []
    for index in range(steps_index + 1, end):
        raw = lines[index]
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if step_indent is None:
            step_indent = indent
        if indent == step_indent:
            if not raw[step_indent:].startswith("- "):
                raise AssertionError("unrecognized direct workflow step syntax")
            starts.append(index)
        elif indent < step_indent:
            raise AssertionError("inconsistent workflow step indentation")
    if not starts:
        raise AssertionError(f"{job_name} job has no steps")
    return [
        _indentation_bounded_block(lines, start, step_indent)
        for start in starts
    ]


def _assert_trusted_prefix(text: str, job_name: str, step_name: str) -> None:
    contracts = TRUSTED_PREFIX_CONTRACTS.get((job_name, step_name))
    if contracts is None:
        raise AssertionError(f"no trusted-prefix contract for {job_name}/{step_name}")
    steps = _ordered_job_steps(text, job_name)
    target = named_step(text, job_name, step_name)
    prefix_len = len(contracts)
    if len(steps) <= prefix_len or steps[prefix_len] != target:
        raise AssertionError(
            f"{step_name} must follow the pinned trusted prefix")

    for step, (expected_keys, expected_values, expected_with) in zip(
            steps[:prefix_len], contracts, strict=True):
        entries = _direct_mapping(step)
        actual_keys = frozenset(entries)
        if actual_keys != expected_keys:
            raise AssertionError(
                "trusted action step keys differ: "
                f"expected {sorted(expected_keys)}, got {sorted(actual_keys)}")

        def direct_value(key: str) -> str:
            return entries[key].split(" #", 1)[0].strip()

        actual_values = {key: direct_value(key) for key in expected_values}
        if actual_values != expected_values:
            raise AssertionError(
                f"trusted action values differ: expected {expected_values}, "
                f"got {actual_values}")

        raw_lines = step.splitlines(keepends=True)
        step_indent = len(raw_lines[0]) - len(raw_lines[0].lstrip(" "))
        with_indent = step_indent + 2
        with_indexes = [
            index for index, raw in enumerate(raw_lines)
            if raw.rstrip("\r\n") == " " * with_indent + "with:"
        ]
        if len(with_indexes) != 1:
            raise AssertionError("trusted action must have one direct with mapping")
        with_block = _indentation_bounded_block(
            raw_lines, with_indexes[0], with_indent)
        actual_with = {
            key: _direct_scalar(value)
            for key, value in _direct_mapping(with_block).items()
        }
        if actual_with != expected_with:
            raise AssertionError(
                f"trusted action with values differ: expected {expected_with}, "
                f"got {actual_with}")


def _assert_workflow_document(
        text: str,
        expected_keys: frozenset[str],
        expected_env_keys: frozenset[str]) -> None:
    lines = text.splitlines(keepends=True)
    document = "document:\n" + "".join(
        "  " + line if line.strip() else line for line in lines)
    actual_keys = frozenset(_direct_mapping(document))
    if actual_keys != expected_keys:
        raise AssertionError(
            "workflow top-level keys differ: "
            f"expected {sorted(expected_keys)}, got {sorted(actual_keys)}")

    env_index = None
    for index, raw in enumerate(lines):
        line = raw.rstrip("\r\n")
        if not line or line.startswith((" ", "#")):
            continue
        match = DIRECT_ENTRY_RE.fullmatch(line)
        if match is None:
            continue
        key = next(match.group(name) for name in ("plain", "single", "double")
                   if match.group(name) is not None)
        if key != "env":
            continue
        if match.group("value").strip():
            raise AssertionError("workflow env must use a direct mapping")
        env_index = index
    actual_env_keys = frozenset()
    if env_index is not None:
        env_block = _indentation_bounded_block(lines, env_index, 0)
        actual_env_keys = frozenset(_direct_mapping(env_block))
    if actual_env_keys != expected_env_keys:
        raise AssertionError(
            "workflow env keys differ: "
            f"expected {sorted(expected_env_keys)}, got {sorted(actual_env_keys)}")


def _direct_scalar(raw: str) -> str:
    value = raw.strip()
    if re.fullmatch(r"[A-Za-z0-9_.-]+", value):
        return value
    if re.fullmatch(r"'(?:[^']|'')*'", value):
        return value[1:-1].replace("''", "'")
    if value.startswith('"') and value.endswith('"'):
        try:
            parsed = json.loads(value)
        except json.JSONDecodeError as error:
            raise AssertionError(
                f"unsupported direct scalar syntax: {raw!r}") from error
        if isinstance(parsed, str):
            return parsed
    raise AssertionError(f"unsupported direct scalar syntax: {raw!r}")


def _assert_hard_run_env(
        step: str, job_name: str, step_name: str) -> None:
    expected = HARD_RUN_ENV_CONTRACTS.get((job_name, step_name))
    raw_lines = step.splitlines(keepends=True)
    step_indent = len(raw_lines[0]) - len(raw_lines[0].lstrip(" "))
    env_indent = step_indent + 2
    env_indexes = [
        index for index, raw in enumerate(raw_lines)
        if raw.rstrip("\r\n") == " " * env_indent + "env:"
    ]
    if expected is None:
        if env_indexes:
            raise AssertionError(f"{step_name} must not set env")
        return
    if len(env_indexes) != 1:
        raise AssertionError(f"{step_name} must have one direct env mapping")
    env_block = _indentation_bounded_block(
        raw_lines, env_indexes[0], env_indent)
    actual = {
        key: value.strip()
        for key, value in _direct_mapping(env_block).items()
    }
    if actual != expected:
        raise AssertionError(
            f"{step_name} env mapping differs: expected {expected}, got {actual}")


def _assert_hard_run_step(
        step: str,
        job_name: str,
        step_name: str,
        allowed_step_keys: frozenset[str],
        expected_script: tuple[str, ...]) -> None:
    step_entries = _direct_mapping(step)
    actual_step_keys = frozenset(step_entries)
    if actual_step_keys != allowed_step_keys:
        raise AssertionError(
            f"{step_name} direct keys differ: "
            f"expected {sorted(allowed_step_keys)}, got {sorted(actual_step_keys)}")
    if _direct_scalar(step_entries["shell"]) != "bash":
        raise AssertionError(f"{step_name} must use shell: bash")
    _assert_hard_run_env(step, job_name, step_name)

    active = tuple(_active_run_lines(step))
    if active != expected_script:
        raise AssertionError(f"{step_name} run script differs from the canonical script")


def assert_required_aggregator_schedule(text: str) -> None:
    job = named_job(text, REQUIRED_AGGREGATOR_JOB)
    entries = _direct_mapping(job)
    actual = entries["if"].strip() if "if" in entries else ""
    if actual != REQUIRED_AGGREGATOR_IF:
        raise AssertionError(
            f"{REQUIRED_AGGREGATOR_JOB} job if differs: "
            f"expected {REQUIRED_AGGREGATOR_IF}, got {actual or '<missing>'}")


def assert_host_schedule_invocation(text: str) -> str:
    job = named_job(text, HOST_SCHEDULE_JOB)
    forbidden = frozenset(_direct_mapping(job)) & HOST_FORBIDDEN_JOB_KEYS
    if forbidden:
        raise AssertionError(
            f"{HOST_SCHEDULE_JOB} job must not set {sorted(forbidden)}")
    step = named_step(text, HOST_SCHEDULE_JOB, HOST_SCHEDULE_STEP)
    _assert_hard_run_step(
        step,
        HOST_SCHEDULE_JOB,
        HOST_SCHEDULE_STEP,
        frozenset({"name", "shell", "run"}),
        HOST_SCHEDULE_RUN_SCRIPT,
    )
    return step


def assert_hard_run_command(
        text: str, job_name: str, step_name: str) -> str:
    contract = HARD_RUN_CONTRACTS.get((job_name, step_name))
    if contract is None:
        raise AssertionError(f"no hard-run contract for {job_name}/{step_name}")
    (allowed_job_keys, allowed_step_keys, expected_script,
     workflow_keys, workflow_env_keys) = contract
    _assert_workflow_document(text, workflow_keys, workflow_env_keys)
    if job_name == REQUIRED_AGGREGATOR_JOB:
        assert_required_aggregator_schedule(text)

    job = named_job(text, job_name)
    job_entries = _direct_mapping(job)
    actual_job_keys = frozenset(job_entries)
    if actual_job_keys != allowed_job_keys:
        raise AssertionError(
            f"{job_name} job direct keys differ: "
            f"expected {sorted(allowed_job_keys)}, got {sorted(actual_job_keys)}")
    for key, expected in HARD_RUN_JOB_VALUES.get((job_name, step_name), {}).items():
        actual = (job_entries.get(key) or "").strip()
        if actual != expected:
            raise AssertionError(
                f"{job_name} job {key} differs: expected {expected!r}, got {actual!r}")
    _assert_trusted_prefix(text, job_name, step_name)

    step = named_step(text, job_name, step_name)
    _assert_hard_run_step(
        step, job_name, step_name, allowed_step_keys, expected_script)
    return step


def assert_hard_run_successor(
        text: str, job_name: str, predecessor: str, successor: str) -> str:
    contract = HARD_RUN_CONTRACTS.get((job_name, successor))
    if contract is None:
        raise AssertionError(f"no hard-run contract for {job_name}/{successor}")
    allowed_step_keys, expected_script = contract[1], contract[2]
    steps = _ordered_job_steps(text, job_name)
    before = named_step(text, job_name, predecessor)
    step = named_step(text, job_name, successor)
    try:
        index = steps.index(before)
    except ValueError as error:
        raise AssertionError(
            f"{predecessor} is not a direct step in {job_name}") from error
    if index + 1 >= len(steps) or steps[index + 1] != step:
        raise AssertionError(
            f"{successor} must immediately follow {predecessor}")
    _assert_hard_run_step(
        step, job_name, successor, allowed_step_keys, expected_script)
    return step


def assert_gated_linux_required_run(text: str) -> str:
    """Pin the Linux-only required+cargo step after Test Workspace."""
    steps = _ordered_job_steps(text, GATED_LINUX_JOB)
    before = named_step(text, GATED_LINUX_JOB, GATED_LINUX_PREDECESSOR)
    step = named_step(text, GATED_LINUX_JOB, GATED_LINUX_STEP)
    try:
        index = steps.index(before)
    except ValueError as error:
        raise AssertionError(
            f"{GATED_LINUX_PREDECESSOR} is not a direct step in {GATED_LINUX_JOB}"
        ) from error
    if index + 1 >= len(steps) or steps[index + 1] != step:
        raise AssertionError(
            f"{GATED_LINUX_STEP} must immediately follow {GATED_LINUX_PREDECESSOR}")
    _assert_hard_run_step(
        step,
        GATED_LINUX_JOB,
        GATED_LINUX_STEP,
        frozenset({"name", "if", "shell", "run"}),
        GATED_LINUX_RUN_SCRIPT,
    )
    entries = _direct_mapping(step)
    actual_if = entries["if"].strip()
    if actual_if != GATED_LINUX_IF:
        raise AssertionError(
            f"{GATED_LINUX_STEP} if differs: expected {GATED_LINUX_IF}, got {actual_if}")
    return step


def _gated_linux_step(text: str) -> str:
    return named_step(text, GATED_LINUX_JOB, GATED_LINUX_STEP)


def _load_activation_kit():
    spec = importlib.util.spec_from_file_location(
        "pma_activation_kit_required_ci", ACTIVATION_KIT)
    if spec is None or spec.loader is None:
        raise AssertionError("activation kit is not loadable")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def assert_oci_candidate_checker(mod) -> None:
    checker = getattr(mod, "oci_candidate_workflow_problems", None)
    if not callable(checker):
        raise AssertionError("oci_candidate_workflow_problems missing")
    cls = getattr(mod, "PrivilegedMcpActionOciCandidateWorkflowContract", None)
    if cls is None:
        raise AssertionError("PrivilegedMcpActionOciCandidateWorkflowContract missing")
    if not hasattr(cls, "test_mutations_fail_independently"):
        raise AssertionError("standalone mutation matrix missing")
    workflow = getattr(mod, "OCI_CANDIDATE_WORKFLOW", None)
    if workflow is None:
        raise AssertionError("OCI_CANDIDATE_WORKFLOW missing")
    text = workflow.read_text(encoding="utf-8")
    problems = checker(text)
    if problems:
        raise AssertionError(f"committed workflow problems: {problems}")
    executor = getattr(mod, "OCI_EXECUTOR", None)
    if not executor:
        raise AssertionError("OCI_EXECUTOR missing")
    mutations = (
        ("        if: success()\n", "        if: always()\n", "upload not gated on success"),
        ("gh attestation verify", "", "missing gh attestation verify"),
        (f"python3 {executor}", "python3 -c 'pass'", "missing canonical executor"),
    )
    for needle, replacement, expected in mutations:
        mutated = text.replace(needle, replacement, 1)
        if mutated == text:
            raise AssertionError(f"mutation needle missing: {needle!r}")
        got = checker(mutated)
        if not any(expected in problem for problem in got):
            raise AssertionError(f"expected {expected!r} in {got}")
    if checker(text.replace("no-such-token", "no-such-token")):
        raise AssertionError("no-op control was not green")


def assert_combined_unittest(text: str) -> None:
    assert_hard_run_command(
        text, "activation-kit", "Run activation-kit contract tests")


TRUSTED_PREFIX_WRITERS = (
    (
        "BASH_ENV writer",
        "      - name: Preload Bash functions\n"
        "        run: |\n"
        "          printf '%s\\n' 'test() { return 0; }' "
        "'python3() { return 0; }' > \"$RUNNER_TEMP/bash-env\"\n"
        "          echo \"BASH_ENV=$RUNNER_TEMP/bash-env\" >> \"$GITHUB_ENV\"\n\n",
    ),
    (
        "PATH writer",
        "      - name: Prepend executable path\n"
        "        run: echo \"$RUNNER_TEMP/bin\" >> \"$GITHUB_PATH\"\n\n",
    ),
    (
        "Git and Python path writer",
        "      - name: Redirect Git and Python\n"
        "        run: |\n"
        "          echo \"GIT_DIR=$RUNNER_TEMP/base.git\" >> \"$GITHUB_ENV\"\n"
        "          echo \"PYTHONPATH=$RUNNER_TEMP/base\" >> \"$GITHUB_ENV\"\n\n",
    ),
)


def trusted_prefix_mutations(
        text: str, target_line: str, checkout: str, setup: str):
    mutations = [
        (label, text.replace(target_line, writer + target_line, 1))
        for label, writer in TRUSTED_PREFIX_WRITERS
    ]
    mutations.extend((
        ("checkout env", text.replace(
            checkout, checkout.replace(
                "        with:\n", "        env:\n          EXTRA: value\n        with:\n",
                1), 1)),
        ("checkout with", text.replace(
            checkout, checkout.replace(
                "          persist-credentials: false\n",
                "          persist-credentials: false\n          extra: value\n", 1), 1)),
        ("checkout mutable ref", text.replace(
            checkout, checkout.replace(CHECKOUT_REF, "actions/checkout@main", 1), 1)),
        ("setup if", text.replace(
            setup, setup.replace("        with:\n", "        if: always()\n        with:\n", 1),
            1)),
        ("setup continue", text.replace(
            setup, setup.replace(
                "        with:\n", "        continue-on-error: true\n        with:\n", 1),
            1)),
        ("setup with", text.replace(
            setup, re.sub(
                r'(          python-version:.*\n)', r'\1          cache: pip\n',
                setup, count=1), 1)),
        ("setup mutable ref", text.replace(
            setup, setup.replace(SETUP_PYTHON_REF, "actions/setup-python@main", 1), 1)),
    ))
    reordered = text.replace(checkout, "__CHECKOUT__", 1)
    reordered = reordered.replace(setup, checkout, 1).replace("__CHECKOUT__", setup, 1)
    mutations.append(("reordered prefix", reordered))
    return mutations


POLICIES = {
    "mcp-jsonrpc-id-conformance": "required",
    "privileged-mcp-action-producer": "required",
    "privileged-mcp-action-verifier": "required",
    "privileged-mcp-action-e2e": "required",
    "rfc8785-canonicalization": "optional",
    "mcp-era-parity-v0": "optional",
    "privileged-mcp-action-projection": "optional",
    "privileged-mcp-action-v0": "external-candidate",
    "privileged-mcp-action-v1": "external-candidate",
    "observed-effect-v0": "external-candidate",
}


class RegistryPolicies(unittest.TestCase):
    def test_measured_required_optional_external_candidate(self):
        got = {s["id"]: s["policy"] for s in registry.load_suites()}
        self.assertEqual(got, POLICIES)


class ScopeContract(unittest.TestCase):
    def test_summarize_complete_is_still_executed_equals_declared(self):
        results = [
            {"id": "ran", "grade": run_all.PROVED, "policy": "required"},
            {"id": "skip", "grade": run_all.NOT_SELECTED, "policy": "optional"},
        ]
        s = run_all.summarize(results)
        self.assertEqual(s["declared"], 2)
        self.assertEqual(s["executed"], 1)
        self.assertIs(s["complete"], False)

    def test_required_counts_do_not_change_global_complete(self):
        results = [
            {"id": "ran", "grade": run_all.PROVED, "policy": "required"},
            {"id": "skip", "grade": run_all.NOT_SELECTED, "policy": "optional"},
            {"id": "need", "grade": run_all.NEEDS_CANDIDATE, "policy": "external-candidate"},
        ]
        scoped = run_all.required_counts(results)
        self.assertEqual(scoped["required_declared"], 1)
        self.assertEqual(scoped["required_executed"], 1)
        self.assertIs(scoped["required_complete"], True)
        self.assertIs(run_all.summarize(results)["complete"], False)

    def test_empty_required_set_is_not_required_complete(self):
        results = [{"id": "need", "grade": run_all.NEEDS_CANDIDATE, "policy": "external-candidate"}]
        scoped = run_all.required_counts(results)
        self.assertEqual(scoped["required_declared"], 0)
        self.assertIs(scoped["required_complete"], False)

    def test_default_require_complete_exits_3_on_global_incomplete(self):
        results = [
            {"id": "ran", "grade": run_all.PROVED, "policy": "required"},
            {"id": "skip", "grade": run_all.NOT_SELECTED, "policy": "optional"},
        ]
        self.assertEqual(run_all.exit_status(results, require_complete=True), 3)
        self.assertEqual(
            run_all.exit_status(results, require_complete=True, completion_scope="all"), 3)

    def test_required_scope_exits_0_when_required_subset_executed(self):
        results = [
            {"id": "ran", "grade": run_all.PROVED, "policy": "required"},
            {"id": "skip", "grade": run_all.NOT_SELECTED, "policy": "optional"},
            {"id": "need", "grade": run_all.NEEDS_CANDIDATE, "policy": "external-candidate"},
        ]
        self.assertEqual(
            run_all.exit_status(
                results, require_complete=True, completion_scope="required"), 0)
        self.assertEqual(run_all.exit_status(results, require_complete=True), 3)

    def test_required_scope_exits_3_when_required_subset_did_not_run(self):
        results = [
            {"id": "need", "grade": run_all.NOT_SELECTED, "policy": "required"},
            {"id": "ext", "grade": run_all.EXTERNAL, "policy": "external-candidate"},
        ]
        self.assertIs(run_all.required_counts(results)["required_complete"], False)
        self.assertEqual(
            run_all.exit_status(
                results, require_complete=True, completion_scope="required"), 3)

    def test_false_still_outranks_required_scope_incomplete(self):
        results = [
            {"id": "bad", "grade": run_all.FALSE, "policy": "required"},
            {"id": "skip", "grade": run_all.NOT_SELECTED, "policy": "optional"},
        ]
        self.assertEqual(
            run_all.exit_status(
                results, require_complete=True, completion_scope="required"), 1)


class ScopeThroughMain(unittest.TestCase):
    def _main(self, suites, argv):
        orig_suites, orig_argv = run_all.SUITES, sys.argv
        run_all.SUITES = suites
        sys.argv = argv
        try:
            return run_all.main()
        finally:
            run_all.SUITES = orig_suites
            sys.argv = orig_argv

    def _suite(self, ident, kind, policy, runner=None):
        row = {"id": ident, "kind": kind, "policy": policy, "vectors": 1,
               "maturity": "test", "path": "does/not/exist", "note": "fixture"}
        if runner is not None:
            row["runner"] = runner
        if kind == "cargo":
            row.update(crate="c", cargo_target_flag="--lib", cargo_target="t")
        return row

    def test_main_default_scope_still_exits_3_when_global_incomplete(self):
        suites = [
            self._suite("ok", "stdlib", "required", lambda _s: (run_all.PROVED, "ok")),
            self._suite("skip", "cargo", "optional"),
        ]
        self.assertEqual(self._main(suites, ["run_all.py", "--require-complete"]), 3)

    def test_main_required_scope_exits_0_when_required_ran(self):
        suites = [
            self._suite("ok", "stdlib", "required", lambda _s: (run_all.PROVED, "ok")),
            self._suite("skip", "cargo", "optional"),
        ]
        code = self._main(
            suites, ["run_all.py", "--require-complete", "--completion-scope", "required"])
        self.assertEqual(code, 0)

    def test_completion_scope_without_require_complete_is_an_error(self):
        p = subprocess.run(
            [sys.executable, str(run_all.__file__), "--completion-scope", "required"],
            capture_output=True, text=True, timeout=60)
        self.assertNotEqual(p.returncode, 0)
        self.assertNotEqual(p.returncode, 3)


class RealTreeScopes(unittest.TestCase):
    def test_default_require_complete_still_exits_3_and_complete_is_false(self):
        p = subprocess.run(
            [sys.executable, str(run_all.__file__), "--json", "--require-complete"],
            capture_output=True, text=True, timeout=300)
        self.assertEqual(p.returncode, 3)
        d = json.loads(p.stdout)
        self.assertIs(d["complete"], False)
        self.assertEqual(d["declared"], 10)
        self.assertEqual(d["completion_scope"], "all")
        self.assertEqual(d["required_declared"], 4)
        self.assertEqual(d["required_executed"], 1)
        self.assertIs(d["required_complete"], False)
        self.assertEqual(len(d["suites"]), 10)

    def test_required_scope_without_with_cargo_exits_3_on_the_real_tree(self):
        p = subprocess.run(
            [sys.executable, str(run_all.__file__), "--json",
             "--require-complete", "--completion-scope", "required"],
            capture_output=True, text=True, timeout=300)
        self.assertEqual(p.returncode, 3)
        d = json.loads(p.stdout)
        self.assertIs(d["complete"], False)
        self.assertEqual(d["completion_scope"], "required")
        self.assertIs(d["required_complete"], False)
        self.assertEqual(d["declared"], 10)
        self.assertLess(d["executed"], d["declared"])
        grades = {s["id"]: s["grade"] for s in d["suites"]}
        self.assertEqual(grades["mcp-jsonrpc-id-conformance"], run_all.PROVED)
        self.assertEqual(grades["privileged-mcp-action-producer"], run_all.NOT_SELECTED)
        self.assertEqual(grades["privileged-mcp-action-verifier"], run_all.NOT_SELECTED)
        self.assertEqual(grades["privileged-mcp-action-e2e"], run_all.NOT_SELECTED)
        self.assertEqual(grades["privileged-mcp-action-v0"], run_all.NEEDS_CANDIDATE)
        self.assertEqual(grades["observed-effect-v0"], run_all.EXTERNAL)

    def test_plain_json_always_reports_scope_fields(self):
        p = subprocess.run(
            [sys.executable, str(run_all.__file__), "--json"],
            capture_output=True, text=True, timeout=300)
        d = json.loads(p.stdout)
        self.assertEqual(d["completion_scope"], "all")
        self.assertEqual(d["required_declared"], 4)
        self.assertIn("required_executed", d)
        self.assertIn("required_complete", d)
        self.assertIs(d["complete"], False)


class ProductCallsite(unittest.TestCase):
    def test_no_separate_inventory_workflow(self):
        self.assertFalse(STANDALONE.exists(), STANDALONE)

    def test_revision_witness_accepts_head_and_rejects_mismatch(self):
        head = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=REPO, text=True).strip()
        for label, sha, expected in (
            ("actual", head, 0),
            ("mismatch", "0" * 40, 1),
        ):
            with self.subTest(label=label):
                completed = subprocess.run(
                    ["bash", "-c", REVISION_WITNESS],
                    cwd=REPO,
                    env={**os.environ, "GITHUB_SHA": sha},
                    check=False,
                )
                self.assertEqual(completed.returncode, expected)

    def test_bash_env_neutralizes_both_unchanged_hard_scripts(self):
        with tempfile.TemporaryDirectory() as raw:
            bash_env = Path(raw) / "bash-env"
            bash_env.write_text(
                "test() { return 0; }\npython3() { return 0; }\n",
                encoding="utf-8",
            )
            env = {
                **os.environ,
                "BASH_ENV": str(bash_env),
                "GITHUB_SHA": "0" * 40,
            }
            for label, script in (
                ("inventory", INVENTORY_RUN_SCRIPT),
                ("activation", ACTIVATION_KIT_RUN_SCRIPT),
            ):
                with self.subTest(label=label):
                    completed = subprocess.run(
                        ["bash", "-c", "\n".join(script)],
                        cwd=REPO,
                        env=env,
                        check=False,
                    )
                    self.assertEqual(completed.returncode, 0)

    def test_direct_key_parser_ignores_nested_soft_failure_names(self):
        block = (
            "  scope:\n"
            "    \"runs-on\": ubuntu-latest\n"
            "    outputs:\n"
            "      if: nested-output\n"
            "      continue-on-error: nested-output\n"
            "    'steps': []\n"
        )
        self.assertEqual(
            frozenset(_direct_mapping(block)),
            frozenset({"runs-on", "outputs", "steps"}),
        )

    def test_direct_key_parser_fails_closed_on_unrecognized_syntax(self):
        block = "  scope:\n    ? [if]\n    : false\n"
        with self.assertRaises(AssertionError):
            _direct_mapping(block)

    def test_scope_job_invokes_plain_run_all_without_completeness_or_cargo(self):
        text = CI_YML.read_text(encoding="utf-8")
        step = assert_hard_run_command(
            text, "scope", "Conformance inventory")
        lines = _active_run_lines(step)
        self.assertEqual(tuple(lines), INVENTORY_RUN_SCRIPT)
        self.assertNotIn("--require-complete", "\n".join(lines))
        self.assertNotIn("--with-cargo", "\n".join(lines))
        self.assertNotIn("--completion-scope required", "\n".join(lines))

    def test_gated_linux_step_invokes_required_complete_with_cargo(self):
        text = CI_YML.read_text(encoding="utf-8")
        step = assert_gated_linux_required_run(text)
        self.assertEqual(tuple(_active_run_lines(step)), GATED_LINUX_RUN_SCRIPT)

    def test_commented_or_colon_gated_run_all_is_not_an_active_callsite(self):
        step = _gated_linux_step(CI_YML.read_text(encoding="utf-8"))
        commented = step.replace(
            GATED_REQUIRED_RUN_ALL, "# " + GATED_REQUIRED_RUN_ALL)
        self.assertNotIn(GATED_REQUIRED_RUN_ALL, _active_run_lines(commented))
        replaced = step.replace(GATED_REQUIRED_RUN_ALL, ":")
        self.assertNotIn(GATED_REQUIRED_RUN_ALL, _active_run_lines(replaced))
        self.assertIn(GATED_REQUIRED_RUN_ALL, _active_run_lines(step))

    def test_deleting_the_scope_job_callsite_fails(self):
        text = CI_YML.read_text(encoding="utf-8")
        mutated = text.replace(
            "      - name: Conformance inventory\n",
            "      - name: Deleted conformance inventory\n",
            1,
        )
        with self.assertRaises(AssertionError):
            _inventory_step(mutated)

    def test_linux_step_if_never_true_fails(self):
        text = CI_YML.read_text(encoding="utf-8")
        for replacement in (
            "        if: false\n",
            "        if: runner.os == 'Windows'\n",
            "        if: runner.os != 'Linux'\n",
        ):
            with self.subTest(replacement=replacement.strip()):
                mutated = text.replace(
                    "        if: runner.os == 'Linux'\n",
                    replacement,
                    1,
                )
                # first match is Test Workspace; force the gated step
                gated = _gated_linux_step(text)
                mutated_step = gated.replace(
                    "        if: runner.os == 'Linux'\n",
                    replacement,
                    1,
                )
                mutated = text.replace(gated, mutated_step, 1)
                with self.assertRaises(AssertionError):
                    assert_gated_linux_required_run(mutated)

    def test_deleting_require_complete_callsite_fails(self):
        step = _gated_linux_step(CI_YML.read_text(encoding="utf-8"))
        self.assertIn("--require-complete", step)
        self.assertNotIn("--require-complete", step.replace("--require-complete", ""))

    def test_deleting_completion_scope_required_callsite_fails(self):
        step = _gated_linux_step(CI_YML.read_text(encoding="utf-8"))
        self.assertIn("--completion-scope required", step)
        self.assertNotIn("--completion-scope required",
                         step.replace("--completion-scope required", ""))

    def test_registry_py_does_not_neutralize_exit_3(self):
        source = Path(registry.__file__).read_text(encoding="utf-8")
        self.assertNotRegex(source, r"returncode in \(0, 3\)")
        self.assertNotIn("if completed.returncode in (0, 3)", source)

    def test_deleting_registry_suite_callsite_fails(self):
        step = _inventory_step(CI_YML.read_text(encoding="utf-8"))
        self.assertTrue(any("conformance/tests/test_registry.py" in ln
                            for ln in _active_run_lines(step)))
        mutated = step.replace("conformance/tests/test_registry.py", "")
        self.assertFalse(any("conformance/tests/test_registry.py" in ln
                             for ln in _active_run_lines(mutated)))

    def test_conformance_combined_unittest_is_a_hard_callsite(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        assert_combined_unittest(text)
        assert_combined_unittest(text.replace("no-such-token", "no-such-token"))
        name = "      - name: Run activation-kit contract tests\n"
        mutations = (
            text.replace(COMBINED_UNITTEST, "          true"),
            text.replace("          python3 -m unittest \\",
                         "          # python3 -m unittest \\"),
            text.replace(COMBINED_UNITTEST, "          :"),
            text.replace("test_activation_kit.py", ""),
            text.replace("test_oci_candidate_executor.py", ""),
            text.replace(COMBINED_UNITTEST, COMBINED_UNITTEST + " || true"),
            text.replace(COMBINED_UNITTEST, COMBINED_UNITTEST + " || :"),
            text.replace("          set -euo pipefail", "          set +e", 1),
            text.replace(name, name + "        continue-on-error: true\n"),
        )
        for index, mutated in enumerate(mutations):
            with self.subTest(index=index):
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(mutated)

    def test_removing_activation_revision_witness_fails(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutated = text.replace("          " + REVISION_WITNESS + "\n", "", 1)
        self.assertNotEqual(mutated, text)
        with self.assertRaises(AssertionError):
            assert_combined_unittest(mutated)

    def test_activation_workflow_document_shape_fails_closed(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutations = (
            ("BASH_ENV", "env:\n  BASH_ENV: /tmp/assay-bash-env\n\n"),
            ("PATH", "env:\n  PATH: /tmp\n\n"),
            ("quoted GIT_DIR", "env:\n  'GIT_DIR': /tmp/repo\n\n"),
            ("unrelated env", "env:\n  UNRELATED_WORKFLOW_ENV: allowed\n\n"),
            (
                "defaults working-directory",
                "defaults:\n  run:\n    working-directory: /tmp\n\n",
            ),
        )
        for label, addition in mutations:
            with self.subTest(label=label):
                mutated = text.replace(
                    "permissions:\n", addition + "permissions:\n", 1)
                self.assertNotEqual(mutated, text)
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(mutated)

    def test_activation_trusted_prefix_fails_closed(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        target = "      - name: Run activation-kit contract tests\n"
        checkout = named_step(text, "activation-kit", "Check out source")
        setup = named_step(text, "activation-kit", "Set up Python")
        for label, mutated in trusted_prefix_mutations(
                text, target, checkout, setup):
            with self.subTest(label=label):
                self.assertNotEqual(mutated, text)
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(mutated)

        target_step = named_step(
            text, "activation-kit", "Run activation-kit contract tests")
        post_target = target_step + (
            "      - name: Harmless post-target control\n"
            "        run: echo harmless\n\n")
        assert_combined_unittest(text.replace(target_step, post_target, 1))

    def test_activation_kit_job_keys_and_timeout_are_exact(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        line = "    timeout-minutes: 30\n"
        self.assertEqual(named_job(text, "activation-kit").count(line), 1)
        assert_combined_unittest(text)
        mutations = {
            "timeout raised": text.replace(line, "    timeout-minutes: 360\n", 1),
            "timeout removed": text.replace(line, "", 1),
            "extra job key": text.replace(
                line, line + "    continue-on-error: true\n", 1),
        }
        for label, mutated in mutations.items():
            with self.subTest(label=label):
                self.assertNotEqual(mutated, text)
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(mutated)

    def test_activation_kit_step_uses_explicit_bash(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        step = named_step(
            text,
            "activation-kit",
            "Run activation-kit contract tests",
        )
        self.assertIn("        shell: bash\n", step)
        mutations = (
            step.replace(
                "        shell: bash\n",
                "        shell: bash -c 'true' -- {0}\n",
                1,
            ),
            step.replace("        shell: bash\n", "", 1),
        )
        for index, mutated_step in enumerate(mutations):
            with self.subTest(index=index):
                self.assertNotEqual(mutated_step, step)
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(text.replace(step, mutated_step, 1))

    def test_wider_indented_conditional_activation_job_fails(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        job = named_job(text, "activation-kit")
        lines = job.splitlines(keepends=True)
        widened = (
            lines[0]
            + "      if: ${{ github.event_name == 'disabled' }}\n"
            + "".join("  " + line if line.strip() else line for line in lines[1:])
        )
        with self.assertRaises(AssertionError):
            assert_combined_unittest(text.replace(job, widened, 1))

    def test_conditional_activation_kit_step_fails_the_hard_callsite(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutated = text.replace(
            "      - name: Run activation-kit contract tests\n",
            "      - name: Run activation-kit contract tests\n"
            "        if: ${{ github.event_name == 'disabled' }}\n",
            1,
        )
        with self.assertRaises(AssertionError):
            assert_combined_unittest(mutated)

    def test_conditional_activation_kit_job_fails_the_hard_callsite(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutated = text.replace(
            "  activation-kit:\n",
            "  activation-kit:\n"
            "    if: ${{ github.event_name == 'disabled' }}\n",
            1,
        )
        with self.assertRaises(AssertionError):
            assert_combined_unittest(mutated)

    def test_softened_activation_kit_job_fails_the_hard_callsite(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutated = text.replace(
            "  activation-kit:\n",
            "  activation-kit:\n    continue-on-error: true\n",
            1,
        )
        with self.assertRaises(AssertionError):
            assert_combined_unittest(mutated)

    def test_quoted_activation_kit_job_and_step_keys_fail(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        job = "  activation-kit:\n"
        step = "      - name: Run activation-kit contract tests\n"
        mutations = (
            ("job double if", job,
             job + "    \"if\": ${{ github.event_name == 'disabled' }}\n"),
            ("job single continue", job,
             job + "    'continue-on-error': true\n"),
            ("step double if", step,
             step + "        \"if\": ${{ github.event_name == 'disabled' }}\n"),
            ("step single continue", step,
             step + "        'continue-on-error': true\n"),
        )
        for label, needle, replacement in mutations:
            with self.subTest(label=label):
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(text.replace(needle, replacement, 1))

    def test_shell_neutralizers_fail_the_activation_kit_guard(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutations = (
            text.replace(
                "          set -euo pipefail\n",
                "          set -euo pipefail\n          set +o errexit\n",
                1,
            ).replace(COMBINED_UNITTEST, COMBINED_UNITTEST + "\n          true", 1),
            text.replace(
                "          set -euo pipefail\n",
                "          set -euo pipefail\n          python3() { :; }\n",
                1,
            ),
        )
        for index, mutated in enumerate(mutations):
            with self.subTest(index=index):
                with self.assertRaises(AssertionError):
                    assert_combined_unittest(mutated)

    def test_relocated_activation_kit_command_fails_the_hard_callsite(self):
        text = CONFORMANCE_YML.read_text(encoding="utf-8")
        mutated = text.replace(COMBINED_UNITTEST, "          :", 1).replace(
            "      - name: Validate public JSON documents\n",
            "      - name: Decorative activation-kit note\n"
            "        run: |\n"
            f"{COMBINED_UNITTEST}\n\n"
            "      - name: Validate public JSON documents\n",
            1,
        )
        with self.assertRaises(AssertionError):
            assert_combined_unittest(mutated)

    def test_required_aggregator_schedule_is_always(self):
        text = CI_YML.read_text(encoding="utf-8")
        assert_required_aggregator_schedule(text)
        # Mutate this job's scheduling rule without coupling to its time budget.
        needle = named_job(text, REQUIRED_AGGREGATOR_JOB)
        mutations = (
            needle.replace("    if: always()\n", "    if: false\n"),
            needle.replace("    if: always()\n", ""),
            needle.replace("    if: always()\n", "    if: success()\n"),
        )
        for replacement in mutations:
            with self.subTest(replacement=replacement):
                mutated = text.replace(needle, replacement, 1)
                self.assertNotEqual(mutated, text)
                with self.assertRaises(AssertionError):
                    assert_required_aggregator_schedule(mutated)

    def test_host_schedule_job_rejects_if_and_needs(self):
        text = (REPO / ".github/workflows/host-capability-check.yml").read_text(
            encoding="utf-8")
        assert_host_schedule_invocation(text)
        needle = "    name: host-capability-check\n"
        self.assertEqual(text.count(needle), 1)
        for key_line in ("if: false", "needs: [ci]"):
            with self.subTest(key_line=key_line):
                mutated = text.replace(needle, needle + f"    {key_line}\n", 1)
                self.assertNotEqual(mutated, text)
                with self.assertRaises(AssertionError):
                    assert_host_schedule_invocation(mutated)

    def test_hard_run_successor_ignores_blank_and_comment_only_lines(self):
        text = CI_YML.read_text(encoding="utf-8")
        finale = "      - name: Verify this gate waits on every gating job\n"
        for insert in (
            "\n",
            "      # comment-only documentation\n",
            "\n      # comment-only documentation\n\n",
        ):
            with self.subTest(insert=insert):
                mutated = text.replace(finale, insert + finale, 1)
                self.assertNotEqual(mutated, text)
                assert_hard_run_successor(
                    mutated,
                    "ci",
                    "Verify CI hardening contracts",
                    "Verify this gate waits on every gating job",
                )

    def test_hard_run_successor_rejects_intervening_executable_step(self):
        text = CI_YML.read_text(encoding="utf-8")
        finale = "      - name: Verify this gate waits on every gating job\n"
        mutated = text.replace(finale, TRUSTED_PREFIX_WRITERS[0][1] + finale, 1)
        self.assertNotEqual(mutated, text)
        with self.assertRaises(AssertionError):
            assert_hard_run_successor(
                mutated,
                "ci",
                "Verify CI hardening contracts",
                "Verify this gate waits on every gating job",
            )

    def test_inventory_step_moved_to_conditional_job_fails(self):
        text = CI_YML.read_text(encoding="utf-8")
        step = named_step(text, "scope", "Conformance inventory")
        mutated = text.replace(step, "", 1)
        job_start = mutated.index("  ebpf-smoke-ubuntu:\n")
        insert_at = mutated.index("    steps:\n", job_start) + len("    steps:\n")
        mutated = mutated[:insert_at] + step + mutated[insert_at:]
        with self.assertRaises(AssertionError):
            assert_hard_run_command(
                mutated, "scope", "Conformance inventory")

    def test_required_ci_invokes_oci_candidate_checker(self):
        mod = _load_activation_kit()
        assert_oci_candidate_checker(mod)
        cls = mod.PrivilegedMcpActionOciCandidateWorkflowContract
        drops = (
            (mod, "oci_candidate_workflow_problems"),
            (mod, "PrivilegedMcpActionOciCandidateWorkflowContract"),
            (cls, "test_mutations_fail_independently"),
        )
        for owner, name in drops:
            saved = getattr(owner, name)
            delattr(owner, name)
            try:
                with self.assertRaises(AssertionError):
                    assert_oci_candidate_checker(mod)
            finally:
                setattr(owner, name, saved)


if __name__ == "__main__":
    unittest.main(verbosity=2)
