#!/usr/bin/env python3
"""Synthetic maintenance barrier tests; never invoke a real VM or scheduler."""
from __future__ import annotations

import json
import importlib.util
import time
import signal
from unittest import mock
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
HEALTH = ROOT / 'infra/bpf-runner/health_check.sh'
OWNER = ROOT / 'infra/bpf-runner/maintenance.py'


class EntryTests(unittest.TestCase):
    def test_missing_state_blocks_even_guest_status(self):
        with tempfile.TemporaryDirectory(prefix='assay-hold-') as tmp:
            home = Path(tmp)
            bin_dir = home / 'bin'
            bin_dir.mkdir()
            witness = home / 'guest-calls'
            (bin_dir / 'curl').write_text('#!/bin/sh\nexit 1\n')
            (bin_dir / 'gh').write_text('#!/bin/sh\nexit 0\n')
            (bin_dir / 'multipass').write_text(
                '#!/bin/sh\nprintf "%s\\n" "$*" >> "$WITNESS"\n'
                'if [ "$1" = info ]; then echo "State: Running"; fi\n')
            for path in bin_dir.iterdir():
                path.chmod(0o700)
            env = {'HOME': tmp, 'PATH': f'{bin_dir}:/opt/homebrew/bin:/usr/bin:/bin',
                   'WITNESS': str(witness), 'LOG_FILE': str(home / 'health.log'),
                   'ASSAY_RUNNER_STATE_DIR': str(home / 'state')}
            result = subprocess.run(['/bin/bash', str(HEALTH), '--status'], env=env,
                                    capture_output=True, text=True, timeout=15)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(witness.exists(), witness.read_text() if witness.exists() else '')


class MaintenanceFixture(unittest.TestCase):
    def setUp(self):
        self.assertTrue(OWNER.is_file(), 'shared owner must exist')
        spec = importlib.util.spec_from_file_location('maintenance', OWNER)
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)
        self.tmp = tempfile.TemporaryDirectory(prefix='assay-state-')
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / 'state'
        with self.module.Store(self.path, initialize=True) as store:
            store.initialize('ready', '', None)

    def read(self):
        return json.loads((self.path / 'state.json').read_text())



class StateTests(MaintenanceFixture):
    def test_darwin_full_sync_failure_never_acknowledges_or_launches(self):
        with self.module.Store(self.path) as store:
            before = self.read()
            with mock.patch.object(self.module.sys, 'platform', 'darwin'), \
                 mock.patch.object(self.module.fcntl, 'F_FULLFSYNC', 51, create=True), \
                 mock.patch.object(self.module.fcntl, 'fcntl', side_effect=OSError('flush failed')):
                with self.assertRaises(OSError):
                    store.pause('maintenance', 60)
                with self.assertRaises(OSError):
                    store.admit('wake')
            self.assertEqual(self.read(), before)

    def test_darwin_syncs_file_and_directory_before_acknowledging(self):
        with self.module.Store(self.path) as store:
            with mock.patch.object(self.module.sys, 'platform', 'darwin'), \
                 mock.patch.object(self.module.fcntl, 'F_FULLFSYNC', 51, create=True), \
                 mock.patch.object(self.module.fcntl, 'fcntl') as flush:
                store.pause('maintenance', 60)
            self.assertEqual(flush.call_count, 2)
            self.assertEqual(flush.call_args_list[-1], mock.call(store.directory, 51))

    def test_huge_numeric_expiry_refuses_without_traceback(self):
        state = self.read()
        state.update(mode='hold', expires_at=10 ** 1000)
        (self.path / 'state.json').write_text(json.dumps(state))
        result = subprocess.run(
            [sys.executable, str(OWNER), '--state-dir', str(self.path), 'status'],
            capture_output=True, text=True, timeout=5)
        self.assertEqual(result.returncode, 78, result.stderr)
        self.assertNotIn('Traceback', result.stderr)

    def test_initialization_never_replaces_existing_state(self):
        before = (self.path / 'state.json').read_bytes()
        with self.module.Store(self.path, initialize=True) as store:
            with self.assertRaises(ValueError):
                store.initialize('ready', '', None)
        self.assertEqual((self.path / 'state.json').read_bytes(), before)

    def test_unsafe_lock_and_directory_refuse(self):
        lock = self.path / 'control.lock'
        linked = self.path / 'other-lock'
        os.link(lock, linked)
        with self.assertRaises(ValueError):
            with self.module.Store(self.path):
                self.fail('hardlinked lock admitted')
        linked.unlink()
        lock.rename(linked)
        lock.symlink_to(linked)
        with self.assertRaises((ValueError, OSError)):
            with self.module.Store(self.path):
                self.fail('symlink lock admitted')
        self.path.chmod(0o755)
        with self.assertRaises(ValueError):
            with self.module.Store(self.path):
                self.fail('unsafe directory admitted')

    def test_pause_renew_and_generation_checked_resume(self):
        with self.module.Store(self.path) as store:
            held = store.pause('maintenance', 60)
            token = held['generation']
            self.assertEqual(store.renew(token, 120)['generation'], token)
            with self.assertRaises(ValueError): store.resume('stale')
            ready = store.resume(token)
            self.assertEqual(ready['mode'], 'ready')
            self.assertNotEqual(ready['generation'], token)
            newer = store.pause('another', 60)
            self.assertNotEqual(newer['generation'], token)
            with self.assertRaises(ValueError): store.resume(token)

    def test_active_hold_refuses_admission(self):
        with self.module.Store(self.path) as store:
            store.pause('maintenance', 60)
            with self.assertRaises(ValueError): store.admit('health')
            self.assertIsNone(self.read()['in_flight'])

    def test_expired_hold_is_preserved_after_normal_completion(self):
        with self.module.Store(self.path) as store:
            held = store.pause('maintenance', 1)
            with mock.patch.object(self.module.time, 'time', return_value=held['expires_at'] + 1):
                token = store.admit('health')
            store.complete(token)
            self.assertEqual(self.read(), held)

    def test_marker_blocks_all_transitions_and_expiry(self):
        with self.module.Store(self.path) as store:
            token = store.admit('health')
            for action in [lambda: store.pause('x',60), lambda: store.resume('x'),
                           lambda: store.renew('x',60), lambda: store.admit('wake')]:
                with self.assertRaises(ValueError): action()
            with self.assertRaises(ValueError): store.complete('other-run')
            self.assertEqual(self.read()['in_flight']['token'],token)
        with self.module.Store(self.path) as store:
            with self.assertRaises(ValueError): store.admit('wake')

    def test_write_failure_does_not_acknowledge_or_launch(self):
        with self.module.Store(self.path) as store:
            before = self.read()
            with mock.patch.object(self.module.os, 'fsync', side_effect=OSError('injected')):
                with self.assertRaises(OSError): store.pause('maintenance',60)
                with self.assertRaises(OSError): store.admit('health')
            self.assertEqual(self.read(),before)

    def test_directory_sync_failure_retains_blocking_admission_without_ack(self):
        with self.module.Store(self.path) as store:
            real=self.module.os.fsync
            def fail_directory(fd):
                if fd == store.directory:raise OSError('injected directory fsync failure')
                return real(fd)
            with mock.patch.object(self.module.os,'fsync',side_effect=fail_directory):
                with self.assertRaises(OSError):store.admit('wake')
            self.assertIsNotNone(self.read()['in_flight'])
            with self.assertRaises(ValueError):store.admit('health')

    def test_interrupted_replace_preserves_previous_hold(self):
        with self.module.Store(self.path) as store:
            previous=store.pause('old hold',60)
            with mock.patch.object(self.module.os,'replace',side_effect=InterruptedError('injected')):
                with self.assertRaises(InterruptedError):store.resume(previous['generation'])
            self.assertEqual(self.read(),previous)

    def test_busy_lock_does_not_acknowledge_pause(self):
        with self.module.Store(self.path):
            result = subprocess.run([sys.executable,str(OWNER),'--state-dir',str(self.path),
                                     '--wait-seconds','0.1','pause','--ttl','60','--reason','x'],
                                    capture_output=True,text=True,timeout=5)
            self.assertEqual(result.returncode,75,result.stderr)
        self.assertEqual(self.read()['mode'],'ready')

    def test_invalid_states_refuse(self):
        good = (self.path/'state.json').read_bytes()
        for data in [b'',b'{}',b'['*17000,good.replace(b'"version": 1',b'"version": true'),
                     good.replace(b'"version": 1',b'"version": 2'),
                     good.replace(b'{',b'{"version": 1,',1)]:
            with self.subTest(data=data[:80]):
                (self.path/'state.json').write_bytes(data)
                with self.module.Store(self.path) as store:
                    with self.assertRaises((ValueError,OSError)):store.admit('health')
        (self.path/'state.json').write_bytes(good)

    def test_unsafe_state_files_refuse(self):
        state=self.path/'state.json'
        state.chmod(0o644)
        with self.module.Store(self.path) as store:
            with self.assertRaises(ValueError):store.admit('health')
        state.chmod(0o600)
        target=self.path/'saved.json'
        state.rename(target)
        state.symlink_to(target)
        with self.module.Store(self.path) as store:
            with self.assertRaises((ValueError,OSError)):store.admit('health')

    def test_missing_state_never_becomes_ready(self):
        (self.path/'state.json').unlink()
        with self.module.Store(self.path) as store:
            with self.assertRaises((ValueError,OSError)):store.admit('health')
        self.assertFalse((self.path/'state.json').exists())


class ControllerTests(MaintenanceFixture):
    def test_wake_service_inspection_preserves_failure_and_absence(self):
        # Execute the real inspection shell text against a fake systemctl. No guest.
        (self.bin / 'systemctl').write_text(
            '#!/bin/sh\n'
            'case "$INSPECTION" in\n'
            ' failed) exit 7;;\n'
            ' failed-with-output) echo "actions.runner.Rul1an-assay.assay-bpf-runner.service enabled"; exit 7;;\n'
            ' present) echo "actions.runner.Rul1an-assay.assay-bpf-runner.service enabled";;\n'
            ' absent) exit 0;;\n'
            ' *) exit 92;;\nesac\n')
        (self.bin / 'systemctl').chmod(0o700)
        (self.bin / 'multipass').write_text('#!' + sys.executable + '\n' + '''
import json, os, subprocess, sys
with open(os.environ['WITNESS'], 'a') as out:
    out.write(json.dumps(sys.argv[1:]) + '\\n')
if sys.argv[1] == 'list':
    print(json.dumps({'list': [{'name': 'assay-bpf-runner', 'state': 'Running'}]}))
elif any('list-unit-files' in arg for arg in sys.argv):
    # Login-shell startup is outside this fixture; preserve its controlled PATH.
    raise SystemExit(subprocess.run(['/bin/bash', '-c', sys.argv[-1]]).returncode)
''')
        for mode in ('failed', 'failed-with-output', 'present', 'absent'):
            with self.subTest(mode=mode):
                self.witness.unlink(missing_ok=True)
                result = subprocess.run(self.invoke('wake'), env=dict(self.env, INSPECTION=mode),
                                        capture_output=True, text=True, timeout=10)
                calls = self.witness.read_text()
                if mode.startswith('failed'):
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn('could not inspect runner service state', result.stdout)
                    self.assertNotIn('svc.sh install', calls)
                else:
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual('svc.sh install' in calls, mode == 'absent')
                self.assertIsNone(self.read()['in_flight'])

    def test_direct_cron_install_records_the_health_script_path(self):
        capture = Path(self.tmp.name) / 'crontab.txt'
        stub = self.bin / 'crontab'
        stub.write_text('#!' + sys.executable + '\n'
                        'import os,sys\nfrom pathlib import Path\n'
                        'if sys.argv[1:] == ["-l"]: raise SystemExit(0)\n'
                        'if sys.argv[1:] != ["-"]: raise SystemExit(91)\n'
                        'Path(os.environ["CRON_CAPTURE"]).write_text(sys.stdin.read())\n')
        stub.chmod(0o700)
        result = subprocess.run(['/bin/bash', str(HEALTH), '--install-cron'],
                                cwd=self.tmp.name, env=dict(self.env, CRON_CAPTURE=str(capture)),
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(capture.exists())
        self.assertIn(str(HEALTH.resolve()), capture.read_text())
        self.assertNotIn('assay-controller', capture.read_text())
        self.assertFalse(self.witness.exists(), 'cron-only route must not touch the VM')
        self.assertIsNone(self.read()['in_flight'])

    def test_fixed_controller_argument_contract(self):
        allowed = [[], ['--status'], ['--recover'], ['--clean-cache'], ['--clear-cache'],
                   ['--heal-cache'], ['--cancel-stale'], ['--cancel-superseded'],
                   ['--prioritize-prs'], ['--optimize-queue'], ['--install-cron']]
        with self.module.Store(self.path) as store:
            result = self.module.SUPERVISOR['Completion']('completed', 0, True, 0)
            with mock.patch.dict(self.module.SUPERVISOR,
                                 run_command=mock.Mock(return_value=result)):
                for args in allowed:
                    with self.subTest(args=args):
                        self.module.controller(store, 'health', args)
                        command = self.module.SUPERVISOR['run_command'].call_args.args[0]
                        self.assertEqual(command[5:], args)
                for name, args in [('health', ['--unknown']), ('health', ['--status', 'extra']),
                                   ('wake', ['--status']), ('unknown', [])]:
                    with self.subTest(name=name, args=args):
                        before = self.module.SUPERVISOR['run_command'].call_count
                        with self.assertRaises(ValueError):
                            self.module.controller(store, name, args)
                        self.assertEqual(self.module.SUPERVISOR['run_command'].call_count, before)
                        self.assertIsNone(self.read()['in_flight'])

    # Real fixed entry points, real flock and supervisor; fake external tools only.
    def setUp(self):
        super().setUp()
        self.bin = Path(self.tmp.name) / 'bin'
        self.bin.mkdir()
        self.witness = Path(self.tmp.name) / 'calls'
        code = """import json, os, sys, time
with open(os.environ['WITNESS'],'a') as out:
 record=json.dumps({'args':sys.argv[1:],'pid':os.getpid(),'pgid':os.getpgrp()})+'\\n'
 if os.environ.get('WITNESS_DELAY'):
  time.sleep(float(os.environ['WITNESS_DELAY']))
  out.write(record[:10]); out.flush()
  time.sleep(float(os.environ['WITNESS_DELAY']))
  out.write(record[10:])
 else: out.write(record)
if os.environ.get('HANG'): time.sleep(float(os.environ['HANG']))
if sys.argv[1] == 'info': print('State: Running')
if sys.argv[1] == 'list': print(json.dumps({'list':[{'name':'assay-bpf-runner','state':'Running'}]}))
if any('list-unit-files' in a for a in sys.argv): print('yes')
"""
        (self.bin/'multipass').write_text('#!' + sys.executable + '\n' + code)
        for name, exitcode in [('gh',0),('curl',1)]:
            (self.bin/name).write_text(f'#!/bin/sh\nexit {exitcode}\n')
        for file in self.bin.iterdir():file.chmod(0o700)
        self.env = {'HOME':self.tmp.name,'PATH':f'{self.bin}:/opt/homebrew/bin:/usr/bin:/bin',
                    'WITNESS':str(self.witness),'LOG_FILE':str(Path(self.tmp.name)/'health.log'),
                    'ASSAY_RUNNER_STATE_DIR':str(self.path),
                    'ASSAY_RUNNER_CLEANUP_SECONDS':'1','ASSAY_RUNNER_DEADLINE_SECONDS':'5'}

    def invoke(self,name):
        script = HEALTH if name=='health' else ROOT/'infra/bpf-runner/wake-reconcile.sh'
        return ['/bin/bash',str(script)] + (['--status'] if name=='health' else [])

    def test_both_entry_points_admit_ready_and_refuse_hold(self):
        for name in ('health','wake'):
            with self.subTest(controller=name):
                result=subprocess.run(self.invoke(name),env=self.env,capture_output=True,text=True,timeout=10)
                self.assertEqual(result.returncode,0,result.stdout+result.stderr)
                self.assertIn('"group_absent": true',result.stderr)
                self.assertIsNone(self.read()['in_flight'])
                self.assertTrue(self.witness.read_text())
                self.witness.unlink()
        with self.module.Store(self.path) as store:store.pause('work',60)
        for name in ('health','wake'):
            result=subprocess.run(self.invoke(name),env=self.env,capture_output=True,text=True,timeout=10)
            self.assertNotEqual(result.returncode,0)
            self.assertFalse(self.witness.exists())

    def test_deadline_retains_marker_and_blocks_other_controller(self):
        result=subprocess.run(self.invoke('wake'),env=dict(self.env,HANG='30',ASSAY_RUNNER_DEADLINE_SECONDS='.2'),
                              capture_output=True,text=True,timeout=8)
        self.assertEqual(result.returncode,124,result.stderr)
        self.assertIn('"termination": "deadline"',result.stderr)
        self.assertIsNotNone(self.read()['in_flight'])
        before=self.witness.read_bytes()
        other=subprocess.run(self.invoke('health'),env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(other.returncode,0)
        self.assertEqual(self.witness.read_bytes(),before)

    def test_owner_kill_keeps_marker_and_prevents_reentry(self):
        process=subprocess.Popen(self.invoke('wake'),env=dict(self.env,HANG='30',WITNESS_DELAY='.2'),
                                 stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        pgid=None
        try:
            deadline=time.monotonic()+5
            while time.monotonic()<deadline:
                try:
                    lines=self.witness.read_text().splitlines(keepends=True)
                    if lines and lines[0].endswith('\n'):
                        pgid=json.loads(lines[0])['pgid']
                        break
                except (FileNotFoundError,json.JSONDecodeError):
                    pass
                time.sleep(.01)
            self.assertIsNotNone(pgid, 'complete witness record must arrive before owner kill')
            self.assertNotEqual(pgid,os.getpgrp())
            self.assertIsNotNone(self.read()['in_flight'])
            process.kill()
            process.wait(timeout=3)
            other=subprocess.run(self.invoke('health'),env=self.env,capture_output=True,timeout=5)
            self.assertNotEqual(other.returncode,0)
            self.assertIsNotNone(self.read()['in_flight'])
        finally:
            if pgid is not None:
                try:os.killpg(pgid,signal.SIGKILL)
                except ProcessLookupError:pass
            # If no complete witness arrived, let the live supervisor clean its
            # child group rather than orphaning an unrecorded group with SIGKILL.
            if process.poll() is None:process.terminate()
            process.communicate(timeout=3)

    def test_owner_termination_retains_marker(self):
        process = subprocess.Popen(self.invoke('wake'), env=dict(self.env, HANG='30'),
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            deadline = time.monotonic() + 5
            while not self.witness.exists() and time.monotonic() < deadline:
                time.sleep(.01)
            self.assertTrue(self.witness.exists(), 'controller must have started')
            process.terminate()
            _, err = process.communicate(timeout=5)
            self.assertNotEqual(process.returncode, 0, err)
            self.assertIn(b'"termination": "interrupted"', err)
            self.assertIsNotNone(self.read()['in_flight'])
            before = self.witness.read_bytes()
            other = subprocess.run(self.invoke('health'), env=self.env,
                                   capture_output=True, timeout=5)
            self.assertNotEqual(other.returncode, 0)
            self.assertEqual(self.witness.read_bytes(), before)
        finally:
            if process.poll() is None:
                process.kill()
                process.communicate(timeout=3)

    def test_missing_supervisor_completion_keeps_marker(self):
        with self.module.Store(self.path) as store:
            with mock.patch.dict(self.module.SUPERVISOR,
                                 run_command=mock.Mock(side_effect=OSError('lost completion'))):
                with self.assertRaises(OSError):
                    self.module.controller(store, 'wake', [])
            self.assertIsNotNone(self.read()['in_flight'])
            with self.assertRaises(ValueError):
                store.admit('health')

    def test_pause_waits_for_controller_then_blocks_both_entry_points(self):
        process=subprocess.Popen(self.invoke('wake'),env=dict(self.env,HANG='.15'),
                                 stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        try:
            deadline=time.monotonic()+5
            while not self.witness.exists() and time.monotonic()<deadline:time.sleep(.01)
            self.assertTrue(self.witness.exists())
            contender=subprocess.run(self.invoke('health'),env=self.env,capture_output=True,timeout=5)
            self.assertEqual(contender.returncode,75)
            paused=subprocess.run([sys.executable,str(OWNER),'--state-dir',str(self.path),
                '--wait-seconds','5','pause','--ttl','60','--reason','maintenance'],
                capture_output=True,text=True,timeout=8)
            self.assertEqual(paused.returncode,0,paused.stderr)
            out,err=process.communicate(timeout=3)
            self.assertEqual(process.returncode,0,err)
            before=self.witness.read_bytes()
            for name in ('health','wake'):
                result=subprocess.run(self.invoke(name),env=self.env,capture_output=True,timeout=3)
                self.assertNotEqual(result.returncode,0)
            self.assertEqual(self.witness.read_bytes(),before)
        finally:
            if process.poll() is None:
                process.terminate()
                process.communicate(timeout=5)

    def test_killed_owner_after_marker_before_launch_stays_blocked(self):
        driver = """import os, runpy, signal, sys
from pathlib import Path
m=runpy.run_path(sys.argv[1])
with m['Store'](Path(sys.argv[2])) as store:
 store.admit('wake')
 os.kill(os.getpid(),signal.SIGKILL)
"""
        killed=subprocess.run([sys.executable,'-c',driver,str(OWNER),str(self.path)],
                              capture_output=True,timeout=5)
        self.assertEqual(killed.returncode,-signal.SIGKILL)
        self.assertIsNotNone(self.read()['in_flight'])
        result=subprocess.run(self.invoke('wake'),env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(result.returncode,0)
        self.assertFalse(self.witness.exists())

    def test_completed_status_124_and_125_can_clear_but_uncertain_cannot(self):
        for kind, status, absent, clear in [('completed',0,True,True),('completed',1,True,True),
                ('completed',124,True,True),('completed',125,True,True),
                ('deadline',-15,True,False),('interrupted',0,True,False),
                ('cleanup_failed',0,False,False),('not_started',None,False,False)]:
            with self.subTest(kind=kind,status=status):
                with self.module.Store(self.path) as store:
                    result=self.module.SUPERVISOR['Completion'](kind,status,absent,0)
                    with mock.patch.dict(self.module.SUPERVISOR,run_command=mock.Mock(return_value=result)):
                        self.module.controller(store,'wake',[])
                    self.assertEqual(self.read()['in_flight'] is None,clear)
                    # Test reset only; no such recovery shortcut exists in the CLI.
                    state=store.read();state['in_flight']=None;store.write(state)


if __name__ == '__main__':
    unittest.main()
