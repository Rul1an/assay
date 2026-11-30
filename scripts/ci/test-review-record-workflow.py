#!/usr/bin/env python3
"""Mutation oracle for the review-record workflow contract."""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
CHECKER = REPO / "scripts/ci/check-review-record-workflow.py"

spec = importlib.util.spec_from_file_location("review_record_workflow", CHECKER)
if spec is None or spec.loader is None:
    raise RuntimeError(f"cannot load {CHECKER}")
contract = importlib.util.module_from_spec(spec)
spec.loader.exec_module(contract)


def replace_once(text: str, old: str, new: str) -> str:
    if text.count(old) != 1:
        raise AssertionError(f"mutation anchor count for {old!r}: {text.count(old)}")
    return text.replace(old, new, 1)


class ReviewRecordWorkflowMutations(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow = contract.WORKFLOW.read_text(encoding="utf-8")
        cls.ci = contract.CI_WORKFLOW.read_text(encoding="utf-8")
        cls.host = contract.HOST_WORKFLOW.read_text(encoding="utf-8")
        cls.assert_clean(cls.workflow, cls.ci, cls.host)

    @classmethod
    def assert_clean(cls, workflow: str, ci: str, host: str) -> None:
        problems = contract.contract_problems(workflow, ci, host)
        if problems:
            raise AssertionError("; ".join(problems))

    def assert_mutation_bites(
        self, *, workflow: str | None = None, ci: str | None = None,
        host: str | None = None,
    ) -> None:
        problems = contract.contract_problems(
            workflow if workflow is not None else self.workflow,
            ci if ci is not None else self.ci,
            host if host is not None else self.host,
        )
        self.assertTrue(problems, "mutation survived")

    def test_noop_control_stays_green(self) -> None:
        self.assert_clean(self.workflow + "\n# no-op control\n", self.ci, self.host)

    def test_trigger_is_required(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "  pull_request:\n", "  workflow_dispatch:\n"))

    def test_path_filter_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow,
            "    types: [opened, reopened, synchronize, ready_for_review]\n",
            "    types: [opened, reopened, synchronize, ready_for_review]\n"
            "    paths: ['scripts/**']\n"))

    def test_ready_for_review_is_required(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, ", ready_for_review]", "]"))

    def test_job_name_is_pinned(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "    name: review-record-check\n", "    name: review-record\n"))

    def test_job_if_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "    runs-on: ubuntu-24.04\n",
            "    runs-on: ubuntu-24.04\n    if: always()\n"))

    def test_job_needs_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "    runs-on: ubuntu-24.04\n",
            "    runs-on: ubuntu-24.04\n    needs: setup\n"))

    def test_job_matrix_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "    runs-on: ubuntu-24.04\n",
            "    runs-on: ubuntu-24.04\n    strategy:\n      matrix: {python: ['3.12']}\n"))

    def test_continue_on_error_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "    timeout-minutes: 5\n",
            "    timeout-minutes: 5\n    continue-on-error: true\n"))

    def test_checkout_ref_is_pinned_to_base(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "ref: ${{ github.event.pull_request.base.sha }}", "ref: main"))

    def test_default_checkout_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow,
            "        with:\n          ref: ${{ github.event.pull_request.base.sha }}\n"
            "          persist-credentials: false\n", ""))

    def test_persist_credentials_is_required(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "          persist-credentials: false\n", ""))

    def test_base_witness_is_required(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow,
            '          test "$(git rev-parse HEAD)" = '
            '"${{ github.event.pull_request.base.sha }}"\n',
            "          git rev-parse HEAD\n"))

    def test_nothing_executes_before_checkout(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "      - name: Check out trusted base\n",
            "      - name: Untrusted prelude\n        run: echo unsafe\n"
            "      - name: Check out trusted base\n"))

    def test_repository_secret_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, "GITHUB_TOKEN: ${{ github.token }}",
            "GITHUB_TOKEN: ${{ secrets.REVIEW_TOKEN }}"))

    def test_pr_argument_is_required(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, ' --pr "$PR_NUMBER"', " --self-test"))

    def test_shell_success_fallback_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, ' --pr "$PR_NUMBER"\n', ' --pr "$PR_NUMBER" || true\n'))

    def test_unconditional_success_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, ' --pr "$PR_NUMBER"\n',
            ' --pr "$PR_NUMBER"\n          exit 0\n'))

    def test_set_plus_e_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow,
            "          set -euo pipefail\n"
            '          python3 scripts/ci/assay_review_record_check.py --pr "$PR_NUMBER"\n',
            "          set +e\n"
            '          python3 scripts/ci/assay_review_record_check.py --pr "$PR_NUMBER"\n'))

    def test_host_required_root_is_pinned(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "      - name: Verify review-record workflow contract\n",
            "      - name: Review-record contract removed\n"))

    def test_ci_required_root_is_pinned(self) -> None:
        self.assert_mutation_bites(ci=replace_once(
            self.ci, "      - name: Verify review-record workflow contract\n",
            "      - name: Review-record contract removed\n"))

    def test_checkout_action_sha_is_pinned(self) -> None:
        self.assert_mutation_bites(workflow=replace_once(
            self.workflow, contract.CHECKOUT_ACTION, "actions/checkout@main"))

    # Host-capability gatekeeper runs from the PR's base (outside-audit F-005).
    HOST_CHECKER_PR = 'python3 .trusted-base/scripts/ci/assay_host_capability_check.py --pr "$PR_NUMBER"'

    def test_host_trusted_checkout_is_required(self) -> None:
        start = self.host.index("      - name: Check out trusted base\n")
        end = self.host.index("      - name: Witness trusted base\n")
        self.assert_mutation_bites(host=self.host[:start] + self.host[end:])

    def test_host_trusted_checkout_takes_the_resolved_base(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "          ref: ${{ steps.trusted-base.outputs.sha }}\n",
            "          ref: ${{ github.sha }}\n"))

    def test_host_trusted_checkout_stays_apart(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "          path: .trusted-base\n", ""))

    def test_host_trusted_checkout_has_no_credentials(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host,
            "          path: .trusted-base\n          persist-credentials: false\n",
            "          path: .trusted-base\n          persist-credentials: true\n"))

    def test_host_proof_is_judged_by_the_base_checker(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, self.HOST_CHECKER_PR,
            'python3 scripts/ci/assay_host_capability_check.py --pr "$PR_NUMBER"'))

    def test_host_pr_checker_beside_the_base_checker_is_forbidden(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "          " + self.HOST_CHECKER_PR + "\n",
            '          python3 scripts/ci/assay_host_capability_check.py --pr "$PR_NUMBER" || true\n'
            "          " + self.HOST_CHECKER_PR + "\n"))

    def test_host_self_test_runs_the_base_checker(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "run: python3 .trusted-base/scripts/ci/assay_host_capability_check.py --self-test",
            "run: python3 scripts/ci/assay_host_capability_check.py --self-test"))

    def test_host_witness_cannot_be_neutralised(self) -> None:
        line = 'test "$(git -C .trusted-base rev-parse HEAD)" = "${{ steps.trusted-base.outputs.sha }}"'
        for new in (line + " || true", "# " + line):
            with self.subTest(new=new):
                self.assert_mutation_bites(host=replace_once(self.host, line, new))

    def test_host_witness_step_cannot_be_skipped(self) -> None:
        for extra in ("        if: false\n", "        continue-on-error: true\n"):
            with self.subTest(extra=extra):
                self.assert_mutation_bites(host=replace_once(
                    self.host, "      - name: Witness trusted base\n",
                    "      - name: Witness trusted base\n" + extra))

    def test_host_proof_step_cannot_be_skipped(self) -> None:
        # Review finding F005-VALIDATE-NEUTRALIZE: the judging step itself, not only its run line.
        for extra in ("        if: false\n", "        continue-on-error: true\n",
                      "        timeout-minutes: 1\n"):
            with self.subTest(extra=extra):
                self.assert_mutation_bites(host=replace_once(
                    self.host, "      - name: Validate host-capability proof\n",
                    "      - name: Validate host-capability proof\n" + extra))

    def test_host_proof_environment_is_pinned(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host, "          EXPECTED_HEAD_SHA: ${{ inputs.expected_head_sha }}\n",
            "          EXPECTED_HEAD_SHA: ''\n"))

    def test_host_proof_head_guard_is_pinned(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host,
            '            if [[ "$GITHUB_SHA" != "$EXPECTED_HEAD_SHA" ]]; then\n',
            '            if false; then\n'))

    def test_no_step_runs_the_pr_checker(self) -> None:
        extra = ("      - name: Early check\n        shell: bash\n"
                 "        run: python3 scripts/ci/assay_host_capability_check.py --self-test\n\n")
        self.assert_mutation_bites(host=replace_once(
            self.host, "      - name: Resolve trusted base\n",
            extra + "      - name: Resolve trusted base\n"))

    def test_no_run_style_hides_a_pr_checker(self) -> None:
        # Re-review residual: folded and stripped block scalars are run text too.
        for style in (">", "|-", ">-"):
            with self.subTest(style=style):
                extra = (f"      - name: Early check\n        shell: bash\n        run: {style}\n"
                         "          python3 scripts/ci/assay_host_capability_check.py --self-test\n\n")
                self.assert_mutation_bites(host=replace_once(
                    self.host, "      - name: Resolve trusted base\n",
                    extra + "      - name: Resolve trusted base\n"))

    def test_no_second_job_in_the_host_workflow(self) -> None:
        extra = ("  early:\n    name: early\n    runs-on: ubuntu-24.04\n    steps:\n"
                 "      - shell: bash\n        run: echo a second job beside check\n")
        self.assert_mutation_bites(host=replace_once(self.host, "jobs:\n", "jobs:\n" + extra))

    def test_host_job_cannot_swallow_a_failed_proof(self) -> None:
        for extra in ("    continue-on-error: true\n", "    strategy:\n      fail-fast: false\n"):
            with self.subTest(extra=extra):
                self.assert_mutation_bites(host=replace_once(
                    self.host, "    name: host-capability-check\n",
                    "    name: host-capability-check\n" + extra))

    def test_host_resolve_refuses_a_missing_base(self) -> None:
        self.assert_mutation_bites(host=replace_once(
            self.host,
            "          if [[ ! \"$base\" =~ ^[0-9a-f]{40}$ ]]; then\n"
            "            echo \"no trusted base for PR #${PR_NUMBER}: '${base}'\" >&2\n"
            "            exit 2\n"
            "          fi\n", ""))

    def test_host_trusted_base_steps_stay_before_the_checker(self) -> None:
        block_start = self.host.index("      - name: Resolve trusted base\n")
        block_end = self.host.index("      - name: Checker self-test\n")
        block = self.host[block_start:block_end]
        moved = self.host[:block_start] + self.host[block_end:]
        # Lands right after the proof step: every other pinned adjacency stays intact, so only
        # the trusted-base order rule can refuse it.
        tail = "      - name: Verify required CI aggregator scheduling\n"
        self.assert_mutation_bites(host=replace_once(moved, tail, block + tail))

    def test_extra_job_is_forbidden(self) -> None:
        self.assert_mutation_bites(workflow=self.workflow + (
            "\n  extra:\n    runs-on: ubuntu-latest\n    steps:\n"
            "      - run: echo extra\n"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
