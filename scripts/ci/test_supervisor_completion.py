#!/usr/bin/env python3
"""Completion evidence for the maintenance owner; synthetic commands only."""
from __future__ import annotations
import importlib.util
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('supervisor', ROOT / 'scripts/precommit/run-with-timeout.py')
supervisor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(supervisor)


class CompletionTests(unittest.TestCase):
    def run_command(self, command, seconds=2):
        self.assertTrue(callable(getattr(supervisor, 'run_command', None)),
                        'supervisor must expose termination kind separately from child status')
        return supervisor.run_command(command, seconds, .3, os.getppid(), [], require_absence=True)

    def test_child_status_is_not_a_timeout_or_cleanup_class(self):
        for code in (0, 1, 124, 125):
            with self.subTest(code=code):
                result = self.run_command([sys.executable, '-c', f'raise SystemExit({code})'])
                self.assertEqual(result.kind, 'completed')
                self.assertEqual(result.child_status, code)
                self.assertEqual(result.exit_code, code)
                self.assertTrue(result.group_absent)

    def test_real_deadline_is_distinct_from_child_124(self):
        result = self.run_command([sys.executable, '-c', 'import time; time.sleep(30)'], .1)
        self.assertEqual(result.kind, 'deadline')
        self.assertEqual(result.exit_code, 124)
        self.assertIsNotNone(result.child_status)
        self.assertTrue(result.group_absent)

    def test_signal_delivery_does_not_prove_absence(self):
        self.assertTrue(hasattr(supervisor, 'group_absent'))
        with mock.patch.object(supervisor, 'group_absent', return_value=False):
            result = self.run_command([sys.executable, '-c', 'pass'])
        self.assertEqual(result.kind, 'cleanup_failed')
        self.assertEqual(result.child_status, 0)
        self.assertEqual(result.exit_code, 125)
        self.assertFalse(result.group_absent)

    def test_probe_permission_denied_is_not_absence(self):
        self.assertTrue(hasattr(supervisor, 'group_absent'))
        with mock.patch.object(os, 'killpg', side_effect=PermissionError(1, 'synthetic')):
            self.assertFalse(supervisor.group_absent(424242, .01))

    def test_probe_waits_for_esrch(self):
        self.assertTrue(hasattr(supervisor, 'group_absent'))
        with mock.patch.object(os, 'killpg', side_effect=[None, ProcessLookupError()]):
            self.assertTrue(supervisor.group_absent(424242, .1))

    def test_nested_timeout_cannot_leave_term_ignoring_child_outside_cleanup(self):
        with tempfile.TemporaryDirectory(prefix='assay-group-') as tmp:
            pidfile=Path(tmp)/'child.json'
            child=Path(tmp)/'child.py'
            child.write_text("import json,os,signal,sys,time\n"
                             "signal.signal(signal.SIGTERM,signal.SIG_IGN)\n"
                             "open(sys.argv[1],'w').write(json.dumps([os.getpid(),os.getpgrp()]))\n"
                             "time.sleep(30)\n")
            command=['bash','-c','source "$1"; timeout .2 "$2" "$3" "$4"; rc=$?; exit "$rc"',
                     'nested',str(ROOT/'infra/bpf-runner/controller-timeout.sh'),
                     sys.executable,str(child),str(pidfile)]
            try:
                result=self.run_command(command,.4)
                self.assertEqual(result.kind,'deadline')
                self.assertTrue(result.group_absent)
                self.assertTrue(pidfile.exists(), 'positive control: child really started')
                import json
                pid,pgid=json.loads(pidfile.read_text())
                with self.assertRaises(ProcessLookupError):os.killpg(pgid,0)
            finally:
                if pidfile.exists():
                    import json
                    pid,pgid=json.loads(pidfile.read_text())
                    self.assertNotEqual(pgid,os.getpgrp())
                    try:os.killpg(pgid,signal.SIGKILL)
                    except ProcessLookupError:pass


class CompositionTests(unittest.TestCase):
    def test_health_timeout_keeps_outer_group(self):
        self.check_group(ROOT / 'infra/bpf-runner/health_check.sh')

    def test_wake_timeout_keeps_outer_group(self):
        self.check_group(ROOT / 'infra/bpf-runner/wake-reconcile.sh')

    def check_group(self, script):
        command = ['bash', '-c', 'source "$1"; timeout 2 "$2" -c "import os; print(os.getpgrp())"; rc=$?; exit "$rc"',
                   'test-composition', str(script), sys.executable]
        process = subprocess.Popen(command, start_new_session=True, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, text=True)
        out, err = process.communicate(timeout=5)
        self.assertEqual(process.returncode, 0, err)
        self.assertEqual(int(out.strip()), process.pid, 'nested timeout detached from admitted group')


if __name__ == '__main__': unittest.main()
