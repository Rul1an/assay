#!/usr/bin/env python3
"""Host-only maintenance admission. No VM commands outside the two fixed controllers.

A retained marker refuses later work; it is not proof of guest/daemon quiescence.
Installation and explicit initialization require the old schedulers to be disabled.
"""
from __future__ import annotations

import argparse
import fcntl
import json
import math
import os
from pathlib import Path
import re
import runpy
import signal
import stat
import sys
import time
import uuid

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
SUPERVISOR = runpy.run_path(str(ROOT / 'scripts/precommit/run-with-timeout.py'))
LIMIT = 16384
MAX_TTL = 604800
CONTROLLERS = {'health': 'health_check.sh', 'wake': 'wake-reconcile.sh'}
HEALTH_ARGS = {'--status', '--recover', '--clean-cache', '--clear-cache', '--heal-cache',
               '--cancel-stale', '--cancel-superseded', '--prioritize-prs', '--optimize-queue',
               '--install-cron'}


def token() -> str:
    return uuid.uuid4().hex


def sync_state(fd):
    os.fsync(fd)
    if sys.platform == 'darwin':
        if not hasattr(fcntl, 'F_FULLFSYNC'):
            raise OSError('Darwin state persistence requires F_FULLFSYNC')
        fcntl.fcntl(fd, fcntl.F_FULLFSYNC)


def positive(value, maximum):
    if type(value) not in (int, float) or not 0 < value <= maximum or not math.isfinite(value):
        raise ValueError(f'expected positive number at most {maximum}')
    return value


def pairs(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError('duplicate state key')
        result[key] = value
    return result


def valid_token(value):
    return isinstance(value, str) and re.fullmatch('[0-9a-f]{32}', value) is not None


def validate(state):
    if not isinstance(state, dict) or set(state) != {
        'version', 'generation', 'mode', 'reason', 'expires_at', 'in_flight'
    }:
        raise ValueError('invalid state fields')
    if type(state['version']) is not int or state['version'] != 1:
        raise ValueError('unknown state version')
    if not valid_token(state['generation']) or state['mode'] not in ('ready', 'hold'):
        raise ValueError('invalid generation or mode')
    if not isinstance(state['reason'], str) or len(state['reason']) > 512:
        raise ValueError('invalid reason')
    if state['mode'] == 'hold':
        positive(state['expires_at'], 1e12)
    elif state['expires_at'] is not None:
        raise ValueError('ready state has an expiry')
    marker = state['in_flight']
    if marker is not None:
        if not isinstance(marker, dict) or set(marker) != {'token', 'controller', 'started_at'}:
            raise ValueError('invalid in-flight marker')
        if not valid_token(marker['token']) or not isinstance(marker['controller'], str) or marker['controller'] not in CONTROLLERS:
            raise ValueError('invalid in-flight identity')
        positive(marker['started_at'], 1e12)
    return state


class Store:
    """One persistent flock inode, and bounded atomic state under that lock."""
    def __init__(self, path: Path, wait=0, initialize=False):
        if not path.is_absolute():
            raise ValueError('state directory must be absolute')
        if not math.isfinite(wait) or not 0 <= wait <= 60:
            raise ValueError('lock wait must be between 0 and 60 seconds')
        self.path, self.wait, self.creating = path, wait, initialize
        self.directory = self.lock = None

    @staticmethod
    def check(fd, directory=False):
        info = os.fstat(fd)
        if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != (0o700 if directory else 0o600):
            raise ValueError('unsafe state ownership or mode')
        if directory:
            if not stat.S_ISDIR(info.st_mode):
                raise ValueError('state directory is not a directory')
        elif not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError('state file must be regular with exactly one link')

    def __enter__(self):
        try:
            if self.creating:
                self.path.mkdir(mode=0o700, parents=True, exist_ok=True)
            self.directory = os.open(self.path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            self.check(self.directory, directory=True)
            flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK
            if self.creating:
                flags |= os.O_CREAT
            self.lock = os.open('control.lock', flags, 0o600, dir_fd=self.directory)
            self.check(self.lock)
            deadline = time.monotonic() + self.wait
            while True:
                try:
                    fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    return self
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise BlockingIOError('maintenance owner is busy') from None
                    time.sleep(.01)
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *_):
        for fd in (self.lock, self.directory):
            if fd is not None:
                os.close(fd)
        self.lock = self.directory = None

    def read(self):
        fd = os.open('state.json', os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=self.directory)
        try:
            self.check(fd)
            if os.fstat(fd).st_size > LIMIT:
                raise ValueError('state exceeds 16 KiB')
            raw = os.read(fd, LIMIT + 1)
            if len(raw) > LIMIT:
                raise ValueError('state exceeds 16 KiB')
        finally:
            os.close(fd)
        return validate(json.loads(raw, object_pairs_hook=pairs))

    def write(self, state):
        raw = json.dumps(validate(state), sort_keys=True, allow_nan=False).encode() + b'\n'
        if len(raw) > LIMIT:
            raise ValueError('state exceeds 16 KiB')
        name = '.state-' + token()
        fd = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW,
                     0o600, dir_fd=self.directory)
        try:
            with os.fdopen(fd, 'wb') as out:
                out.write(raw)
                out.flush()
                sync_state(out.fileno())
            os.replace(name, 'state.json', src_dir_fd=self.directory, dst_dir_fd=self.directory)
            sync_state(self.directory)
        finally:
            try:
                os.unlink(name, dir_fd=self.directory)
            except FileNotFoundError:
                pass
        return state

    def initialize(self, mode, reason, ttl):
        # Never repair/overwrite existing state, even malformed state, implicitly.
        try:
            os.stat('state.json', dir_fd=self.directory, follow_symlinks=False)
        except FileNotFoundError:
            pass
        else:
            raise ValueError('state exists; retain it and establish quiescence before recovery')
        return self.write({'version': 1, 'generation': token(), 'mode': mode, 'reason': reason,
                           'expires_at': time.time() + positive(ttl, MAX_TTL) if mode == 'hold' else None,
                           'in_flight': None})

    def idle(self):
        state = self.read()
        if state['in_flight'] is not None:
            raise ValueError('retained in-flight marker; explicit recovery required')
        return state

    def pause(self, reason, ttl):
        state = self.idle()
        state.update(mode='hold', generation=token(), reason=reason,
                     expires_at=time.time() + positive(ttl, MAX_TTL))
        return self.write(state)

    def held(self, generation):
        state = self.idle()
        if state['mode'] != 'hold' or state['generation'] != generation:
            raise ValueError('hold generation does not match')
        return state

    def renew(self, generation, ttl):
        state = self.held(generation)
        state['expires_at'] = time.time() + positive(ttl, MAX_TTL)
        return self.write(state)

    def resume(self, generation):
        state = self.held(generation)
        state.update(mode='ready', generation=token(), reason='', expires_at=None)
        return self.write(state)

    def admit(self, controller):
        state = self.idle()
        if state['mode'] == 'hold' and time.time() < state['expires_at']:
            raise ValueError('maintenance hold is active')
        marker = {'token': token(), 'controller': controller, 'started_at': time.time()}
        state['in_flight'] = marker
        self.write(state)
        return marker['token']

    def complete(self, run_token):
        state = self.read()
        if state['in_flight'] is None or state['in_flight']['token'] != run_token:
            raise ValueError('completion does not own the marker')
        state['in_flight'] = None
        self.write(state)


def controller(store, name, args):
    if name not in CONTROLLERS or (name == 'wake' and args) or (
        name == 'health' and args and (len(args) != 1 or args[0] not in HEALTH_ARGS)
    ):
        raise ValueError('unknown controller invocation')
    deadline = positive(float(os.environ.get('ASSAY_RUNNER_DEADLINE_SECONDS', '900')), 3600)
    grace = positive(float(os.environ.get('ASSAY_RUNNER_CLEANUP_SECONDS', '5')), 30)
    script = Path(__file__).resolve().parent / CONTROLLERS[name]
    # Source main under the supervisor, not via a forgeable admitted=true flag.
    command = ['/bin/bash', '-c', 'source "$1"; shift; main "$@"', 'assay-controller', str(script), *args]
    received = []
    old_handlers = {}
    for signum in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        old_handlers[signum] = signal.signal(signum, lambda n, _f: received.append(n))
    parent = os.getppid()
    try:
        run_token = store.admit(name)
        result = SUPERVISOR['run_command'](command, deadline, grace, parent, received,
                                            require_absence=True, pass_fds=(store.lock,))
        print(json.dumps({'termination': result.kind, 'child_status': result.child_status,
                          'group_absent': result.group_absent}), file=sys.stderr)
        if result.kind == 'completed' and result.group_absent and not received:
            store.complete(run_token)
        return result.exit_code
    finally:
        for signum, handler in old_handlers.items():
            signal.signal(signum, handler)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--state-dir', type=Path, default=Path(os.environ.get(
        'ASSAY_RUNNER_STATE_DIR', str(Path.home() / '.local/state/assay-bpf-runner'))))
    parser.add_argument('--wait-seconds', type=float, default=0)
    sub = parser.add_subparsers(dest='action', required=True)
    init = sub.add_parser('init')
    init.add_argument('--controllers-disabled', action='store_true', required=True)
    init.add_argument('--mode', choices=('ready', 'hold'), default='hold')
    init.add_argument('--ttl', type=float, default=3600)
    init.add_argument('--reason', default='initialization')
    pause = sub.add_parser('pause')
    pause.add_argument('--ttl', type=float, required=True)
    pause.add_argument('--reason', required=True)
    renew = sub.add_parser('renew')
    renew.add_argument('generation')
    renew.add_argument('--ttl', type=float, required=True)
    resume = sub.add_parser('resume')
    resume.add_argument('generation')
    sub.add_parser('status')
    run = sub.add_parser('controller')
    run.add_argument('name', choices=tuple(CONTROLLERS))
    run.add_argument('args', nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    try:
        with Store(args.state_dir, args.wait_seconds, initialize=args.action == 'init') as store:
            if args.action == 'controller':
                return controller(store, args.name, args.args)
            if args.action == 'init':
                state = store.initialize(args.mode, args.reason, args.ttl)
            elif args.action == 'pause':
                state = store.pause(args.reason, args.ttl)
            elif args.action == 'renew':
                state = store.renew(args.generation, args.ttl)
            elif args.action == 'resume':
                state = store.resume(args.generation)
            else:
                state = store.read()
                state = dict(state, admission=('blocked' if state['in_flight'] else
                             'held' if state['mode'] == 'hold' and time.time() < state['expires_at'] else 'ready'))
            print(json.dumps(state, sort_keys=True))
            return 0
    except BlockingIOError as error:
        print(f'maintenance: busy: {error}', file=sys.stderr)
        return 75
    except (OSError, ValueError, RecursionError) as error:
        print(f'maintenance: refused: {error}', file=sys.stderr)
        return 78


if __name__ == '__main__':
    sys.exit(main())
