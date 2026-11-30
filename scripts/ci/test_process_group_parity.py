#!/usr/bin/env python3
"""One process-group signalling rule, and every place that must follow it.

scripts/ci/lib/process_group.py owns the rule. Standalone files that cannot import
it carry a copy that must be the same function, statement for statement. Files that can
import it must not signal a process group any other way. The expected answers
below are literals owned by this test, so the rule is never its own oracle.
"""

from __future__ import annotations

import ast
import errno
import importlib.util
import itertools
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time
import unittest
from unittest import mock


ROOT = Path(__file__).resolve().parents[2]
LIB = ROOT / "scripts/ci/lib/process_group.py"
COPIES = (
    ROOT / "conformance/privileged-mcp-action-v0/scripts/bounded_process.py",
    ROOT / "scripts/ci/published_release_proxy_phase.py",
    ROOT / "scripts/ci/published_release_offline_phase.py",
    ROOT / "examples/mcp-quickstart/run.py",
    ROOT / "scripts/ci/claude_plugin_install_workflow.py",
)
IMPORTERS = (
    ROOT / "scripts/precommit/run-with-timeout.py",
    ROOT / "scripts/ci/verify-release.sh",
    ROOT / "scripts/ci/test-verify-release.sh",
    ROOT / "scripts/ci/test-s1b-coverage-gate.sh",
)
RULE = "signal_process_group"
POSIX = hasattr(os, "killpg")


def load(path: Path):
    spec = importlib.util.spec_from_file_location(f"parity_{path.stem.replace('-', '_')}", path)
    if spec is None or spec.loader is None:
        raise FileNotFoundError(path)
    module = importlib.util.module_from_spec(spec)
    # dataclasses resolve their module through sys.modules while the body executes.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def python_sources(path: Path) -> list[str]:
    text = path.read_text(encoding="utf-8")
    if path.suffix == ".py":
        return [text]
    bodies = [body for _quote, body in re.findall(
        r"<<-?[ \t]*(['\"]?)PY\1\n(.*?)\n[ \t]*PY\n", text, flags=re.DOTALL)]
    # Deliberately supports only the foreground PY heredoc form above. A backgrounded
    # opener (python3 - <<'PY' &) is not extracted; review those bodies separately.
    # A file with no supported body fails here, but a mixed file can contain both.
    if not bodies:
        raise AssertionError(f"{path.relative_to(ROOT)} has no Python heredoc")
    return bodies


def rule_definition(source: str) -> ast.FunctionDef | None:
    found = [
        node
        for node in ast.walk(ast.parse(source))
        if isinstance(node, ast.FunctionDef) and node.name == RULE
    ]
    if len(found) > 1:
        raise AssertionError(f"{RULE} is defined {len(found)} times")
    return found[0] if found else None


def _negative(node: ast.expr) -> bool:
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
        return True
    if isinstance(node, ast.BinOp):
        # pgid * -1, -1 * pgid, 0 - pgid
        if isinstance(node.op, ast.Mult):
            return any(_negative(side) for side in (node.left, node.right))
        if isinstance(node.op, ast.Sub):
            return isinstance(node.left, ast.Constant) and node.left.value == 0
    return False


def group_signals_outside_rule(source: str) -> list[int]:
    """Line numbers outside the rule that reach killpg or kill a negative pid.

    Covered: os.killpg and any other reference to a killpg attribute or name (an alias of os,
    from os import killpg, killpg passed around), and os.kill (or an alias of os) whose pid is
    written negative (-pgid, pgid * -1, 0 - pgid). Not covered: getattr(os, "killpg") with a
    string, compound expressions such as -pgid - 0 or operator.neg(pgid), a negative pid
    computed into a variable first, and signals sent from the shell (kill -- -pgid).
    Those need review, not this guard. The bare name killpg is conservatively reserved:
    even an unrelated local variable with that name is flagged. This is a bounded
    syntax guard, not Python name resolution or a general data-flow analysis (#3258).
    """
    tree = ast.parse(source)
    inside: set[int] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.FunctionDef) and node.name == RULE:
            inside.update(id(child) for child in ast.walk(node))
    os_names = {"os"} | {
        alias.asname
        for node in ast.walk(tree)
        if isinstance(node, ast.Import)
        for alias in node.names
        if alias.name == "os" and alias.asname
    }
    lines = []
    for node in ast.walk(tree):
        if id(node) in inside:
            continue
        if (isinstance(node, ast.Attribute) and node.attr == "killpg") or (
            isinstance(node, ast.Name) and node.id == "killpg"
        ):
            lines.append(node.lineno)
        elif isinstance(node, ast.ImportFrom) and any(a.name == "killpg" for a in node.names):
            lines.append(node.lineno)
        elif (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
              and node.func.attr == "kill" and isinstance(node.func.value, ast.Name)
              and node.func.value.id in os_names and node.args and _negative(node.args[0])):
            lines.append(node.lineno)
    return sorted(set(lines))


def rule_calls(source: str) -> int:
    return sum(
        1
        for node in ast.walk(ast.parse(source))
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == RULE
    )


def eperm() -> PermissionError:
    return PermissionError(errno.EPERM, "Operation not permitted")


def esrch() -> ProcessLookupError:
    return ProcessLookupError(errno.ESRCH, "No such process")


# (case, killpg answers in order, expected outcome, killpg calls, leader polls)
# None means the signal landed. The clock advances 0.4s per read against the 1.0s
# default window, so a third EPERM is the first one past the deadline.
TABLE = (
    ("signal lands", [None], None, 1, 0),
    ("group already absent", [esrch], None, 1, 0),
    ("orphans reaped by launchd mid-drain", [eperm, eperm, esrch], None, 3, 2),
    ("reaped leader lets the signal land", [eperm, None], None, 2, 1),
    ("member stays unsignalable", [eperm, eperm, eperm], PermissionError, 3, 3),
    ("other kernel refusal is not retried",
     [lambda: OSError(errno.EINVAL, "Invalid argument")], OSError, 1, 0),
)


@unittest.skipUnless(POSIX, "process groups are POSIX")
class ConformanceCleanupTests(unittest.TestCase):
    def check_cleanup(self, answers):
        module = load(ROOT / "conformance/privileged-mcp-action-v0/scripts/bounded_process.py")
        process = mock.Mock(pid=4242)
        process.wait.return_value = 0
        with (
            mock.patch.object(module.os, "killpg", side_effect=answers) as killpg,
            mock.patch.object(module, "_leader_exited_without_reaping", return_value=True),
            mock.patch.object(sys, "platform", "darwin"),
            mock.patch.object(module.time, "monotonic", side_effect=itertools.count(0.0, 0.4)),
            mock.patch.object(module.time, "sleep"),
        ):
            module._terminate_and_reap(process)
        return process, killpg

    def test_persistent_eperm_is_not_success_even_when_the_leader_exited(self):
        with self.assertRaises(PermissionError):
            self.check_cleanup([eperm(), eperm(), eperm()])

    def test_zombie_leader_requires_another_signal_attempt(self):
        process, killpg = self.check_cleanup([eperm(), esrch()])
        self.assertEqual(killpg.call_count, 2)
        process.poll.assert_called_once_with()
        process.wait.assert_called_once_with()

    def test_normal_delivery_and_absence_still_reap(self):
        for answer in (None, esrch()):
            with self.subTest(answer=answer):
                process, killpg = self.check_cleanup([answer])
                killpg.assert_called_once_with(4242, signal.SIGKILL)
                process.wait.assert_called_once_with()


class RuleTableTests(unittest.TestCase):
    def check(self, module, case, answers, expected, calls, polls, with_leader) -> None:
        def killpg(pgid, signum):
            self.assertEqual((pgid, signum), (4242, signal.SIGKILL))
            answer = answers[killpg.calls]
            killpg.calls += 1
            if answer is not None:
                raise answer()

        killpg.calls = 0
        leader = mock.Mock(spec=["poll"]) if with_leader else None
        with (
            mock.patch.object(module.os, "killpg", killpg, create=True),
            mock.patch.object(module.time, "monotonic", side_effect=itertools.count(0.0, 0.4)),
            mock.patch.object(module.time, "sleep"),
        ):
            if expected is None:
                getattr(module, RULE)(4242, signal.SIGKILL, leader)
            else:
                with self.assertRaises(expected) as raised:
                    getattr(module, RULE)(4242, signal.SIGKILL, leader)
                self.assertIs(type(raised.exception), expected, case)
        self.assertEqual(killpg.calls, calls, case)
        if leader is not None:
            self.assertEqual(leader.poll.call_count, polls, case)

    def test_every_implementation_answers_the_table(self) -> None:
        for path in (LIB, *COPIES):
            module = load(path)
            for case, answers, expected, calls, polls in TABLE:
                for with_leader in (True, False):
                    with self.subTest(path=str(path.relative_to(ROOT)), case=case, leader=with_leader):
                        self.check(module, case, answers, expected, calls, polls, with_leader)


class ParityTests(unittest.TestCase):
    def test_copies_are_the_rule_statement_for_statement(self) -> None:
        rule = ast.dump(rule_definition(LIB.read_text(encoding="utf-8")))
        for path in COPIES:
            with self.subTest(path=str(path.relative_to(ROOT))):
                copy = rule_definition(path.read_text(encoding="utf-8"))
                self.assertIsNotNone(copy, f"{path.relative_to(ROOT)} lost its copy of {RULE}")
                self.assertEqual(ast.dump(copy), rule, "copy drifted from lib/process_group.py")

    def test_no_group_signal_bypasses_the_rule(self) -> None:
        for path in (*COPIES, *IMPORTERS):
            with self.subTest(path=str(path.relative_to(ROOT))):
                sources = python_sources(path)
                bypasses = [line for source in sources for line in group_signals_outside_rule(source)]
                self.assertEqual(bypasses, [], "group signal outside signal_process_group")
                self.assertGreater(sum(rule_calls(source) for source in sources), 0,
                                   f"{path.relative_to(ROOT)} no longer calls {RULE}")

    def test_importers_do_not_carry_a_copy(self) -> None:
        for path in IMPORTERS:
            with self.subTest(path=str(path.relative_to(ROOT))):
                for source in python_sources(path):
                    self.assertIsNone(rule_definition(source), "importer defines its own rule")


def wait_until_exited_unreaped(process: subprocess.Popen) -> None:
    deadline = time.monotonic() + 10
    while os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None:
        if time.monotonic() >= deadline:
            raise AssertionError("leader did not exit")
        time.sleep(0.01)


@unittest.skipUnless(POSIX, "process groups are POSIX")
class KernelTests(unittest.TestCase):
    def setUp(self) -> None:
        self.rule = getattr(load(LIB), RULE)

    def test_unreaped_leader_is_reaped_then_proven_absent(self) -> None:
        # State A: only this process can clear its zombie leader. macOS refuses the zombie-only
        # group with EPERM until the rule reaps the leader; Linux delivers the signal to the
        # zombie, so the rule returns unreaped and the caller's wait() reaps it.
        leader = subprocess.Popen(["/bin/sh", "-c", "exit 7"], start_new_session=True)
        wait_until_exited_unreaped(leader)
        self.rule(leader.pid, signal.SIGKILL, leader)
        if sys.platform == "darwin":
            self.assertEqual(leader.returncode, 7)
        else:
            self.assertIsNone(leader.returncode)
        self.assertEqual(leader.wait(timeout=5), 7)
        with self.assertRaises(ProcessLookupError):
            os.killpg(leader.pid, 0)

    def test_unreaped_leader_without_its_handle_is_not_a_clean_stop(self) -> None:
        leader = subprocess.Popen(["/bin/sh", "-c", "exit 0"], start_new_session=True)
        try:
            wait_until_exited_unreaped(leader)
            if sys.platform == "darwin":
                with self.assertRaises(PermissionError):
                    self.rule(leader.pid, signal.SIGKILL, None, 0.2)
            else:
                # Linux signals a zombie-only group without error.
                self.rule(leader.pid, signal.SIGKILL, None, 0.2)
        finally:
            leader.wait()

    def test_orphaned_descendants_are_drained_after_the_leader_is_reaped(self) -> None:
        # State B, the proxy-phase timeout: TERM, reap the leader, then sweep with KILL
        # while the orphaned grandchild may still be a zombie awaiting launchd.
        for _ in range(10):
            leader = subprocess.Popen(
                ["/bin/sh", "-c", "sleep 30 & sleep 30; wait"], start_new_session=True
            )
            time.sleep(0.05)
            self.rule(leader.pid, signal.SIGTERM, leader)
            leader.wait(timeout=5)
            self.rule(leader.pid, signal.SIGKILL, leader)
            with self.assertRaises(ProcessLookupError):
                deadline = time.monotonic() + 2
                while True:
                    try:
                        os.killpg(leader.pid, 0)
                    except PermissionError:
                        pass
                    if time.monotonic() >= deadline:
                        raise AssertionError("process group outlived the sweep")
                    time.sleep(0.01)


if __name__ == "__main__":
    unittest.main()
