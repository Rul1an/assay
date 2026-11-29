#!/usr/bin/env python3
"""Exercise the actual kernel scope step on isolated Git histories; no runner jobs."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[2]


class KernelScopeTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='assay-kernel-scope-')
        self.addCleanup(temporary.cleanup)
        self.repo = Path(temporary.name)
        # Inherited hook Git variables must not select the real checkout/index.
        self.env = {
            'PATH': os.environ['PATH'], 'HOME': temporary.name,
            'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1',
        }
        self.git('init', '-q')
        self.git('config', 'user.name', 'CI fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('config', 'commit.gpgsign', 'false')
        self.git('config', 'diff.renames', 'true')
        for name in ('crates/assay-ebpf/probe.rs', 'docs/archive/unrelated.txt'):
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(name + '\n')
            self.git('add', name)
        self.git('commit', '-qm', 'base')
        self.base = self.git('rev-parse', 'HEAD')

    def git(self, *args):
        return subprocess.check_output(
            ['git', *args], cwd=self.repo, env=self.env, text=True,
            stderr=subprocess.PIPE, timeout=10,
        ).strip()

    def run_scope(self, event='push', base=None, head=None, force='false'):
        workflow = yaml.safe_load((ROOT / '.github/workflows/kernel-matrix.yml').read_text())
        job = workflow['jobs']['check-ebpf-changes']
        selected = [s for s in job['steps'] if s.get('id') == 'check']
        self.assertEqual(len(selected), 1)
        step = selected[0]
        self.assertEqual(set(step), {'name', 'id', 'env', 'shell', 'run'})
        self.assertEqual(step['shell'], 'bash')
        self.assertEqual(step['env'], {
            'EVENT_NAME': '${{ github.event_name }}',
            'FORCE_EBPF': "${{ github.event_name == 'workflow_dispatch' && inputs.force_ebpf == true }}",
            'PR_BASE_SHA': '${{ github.event.pull_request.base.sha }}',
            'PUSH_BEFORE_SHA': '${{ github.event.before }}',
            'HEAD_SHA': '${{ github.sha }}',
        })
        self.assertEqual(job['outputs']['ebpf_changed'], '${{ steps.check.outputs.ebpf_changed }}')
        output = self.repo / 'output.txt'
        summary = self.repo / 'summary.txt'
        output.write_text('')
        summary.write_text('')
        env = self.env | {
            'EVENT_NAME': event, 'FORCE_EBPF': force,
            'PR_BASE_SHA': self.base if base is None else base,
            'PUSH_BEFORE_SHA': self.base if base is None else base,
            'HEAD_SHA': self.git('rev-parse', 'HEAD') if head is None else head,
            'GITHUB_OUTPUT': str(output), 'GITHUB_STEP_SUMMARY': str(summary),
        }
        result = subprocess.run(
            [shutil.which('bash'), '-e', '-o', 'pipefail', '-c', step['run']],
            cwd=self.repo, env=env, capture_output=True, text=True, timeout=15,
        )
        values = dict(line.split('=', 1) for line in output.read_text().splitlines())
        return result, values

    def assert_scope(self, wanted, **kwargs):
        result, values = self.run_scope(**kwargs)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(values.get('ebpf_changed'), wanted, result.stdout)
        self.assertEqual(bool(values['skip_reason']), wanted == 'false')
        return result

    def test_move_out_of_kernel_path_still_selects_kernel(self):
        self.git('mv', 'crates/assay-ebpf/probe.rs', 'docs/archive/probe.rs')
        self.git('commit', '-qm', 'move out')
        # Make sure this fixture really exercises rename detection.
        self.assertIn('R100', self.git('diff', '--name-status', self.base, 'HEAD'))
        for event in ('pull_request', 'push'):
            with self.subTest(event=event):
                result = self.assert_scope('true', event=event)
                self.assertIn('crates/assay-ebpf/probe.rs', result.stdout)
                self.assertIn('docs/archive/probe.rs', result.stdout)

    def test_move_into_kernel_path_selects_kernel(self):
        self.git('mv', 'docs/archive/unrelated.txt', 'crates/assay-ebpf/new.rs')
        self.git('commit', '-qm', 'move in')
        for event in ('pull_request', 'push'):
            with self.subTest(event=event):
                self.assert_scope('true', event=event)

    def test_unrelated_rename_and_empty_diff_stay_skipped(self):
        self.assert_scope('false')
        self.git('mv', 'docs/archive/unrelated.txt', 'docs/archive/renamed.txt')
        self.git('commit', '-qm', 'unrelated rename')
        for event in ('pull_request', 'push'):
            with self.subTest(event=event):
                self.assert_scope('false', event=event)

    def test_deletion_selects_kernel(self):
        self.git('rm', 'crates/assay-ebpf/probe.rs')
        self.git('commit', '-qm', 'delete')
        self.assert_scope('true')

    def test_first_push_keeps_changed_path_detection(self):
        self.git('mv', 'crates/assay-ebpf/probe.rs', 'docs/archive/probe.rs')
        self.git('commit', '-qm', 'first pushed commit')
        for base in ('', '0' * 40):
            with self.subTest(base=base):
                self.assert_scope('true', base=base)

    def test_first_push_root_commit_selects_kernel(self):
        self.assert_scope('true', base='0' * 40)

    def test_first_push_merge_commit_selects_kernel(self):
        self.git('checkout', '-qb', 'kernel-change')
        self.git('mv', 'crates/assay-ebpf/probe.rs', 'docs/archive/probe.rs')
        self.git('commit', '-qm', 'move on side branch')
        self.git('checkout', '-qb', 'other-change', self.base)
        (self.repo / 'docs/archive/unrelated.txt').write_text('independent change\n')
        self.git('add', 'docs/archive/unrelated.txt')
        self.git('commit', '-qm', 'other side')
        self.git('merge', '--no-ff', '-m', 'merge kernel change', 'kernel-change')
        self.assert_scope('true', base='0' * 40)

    def test_manual_override_is_unchanged(self):
        for force in ('true', 'false'):
            with self.subTest(force=force):
                self.assert_scope(force, event='workflow_dispatch', force=force)

    def test_invalid_diff_never_reports_a_clean_skip(self):
        for kwargs in ({'base': 'f' * 40}, {'event': 'pull_request', 'base': ''}, {'head': ''}):
            with self.subTest(kwargs=kwargs):
                result, values = self.run_scope(**kwargs)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn('ebpf_changed', values)

    def test_required_ci_runs_this_suite(self):
        steps = yaml.safe_load((ROOT / '.github/workflows/ci.yml').read_text())['jobs']['ci']['steps']
        matches = [s for s in steps if s.get('name') == 'Verify kernel change scope']
        self.assertEqual(matches, [{
            'name': 'Verify kernel change scope', 'shell': 'bash',
            'run': 'python3 scripts/ci/test_kernel_change_scope.py',
        }])
        setup = next(i for i, s in enumerate(steps)
                     if s.get('name') == 'Editor-release hook pre-commit consumer')
        self.assertLess(setup, steps.index(matches[0]))


if __name__ == '__main__':
    unittest.main(verbosity=2)
