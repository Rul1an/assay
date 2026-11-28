#!/usr/bin/env python3
"""Signal a POSIX process group, or prove it is gone.

kill(2) on a group answers EPERM, not ESRCH, on macOS when every remaining
member is a zombie. Three states produce that EPERM:

  A. the leader exited and this process has not reaped it: only we can clear
     that zombie, so waiting alone never ends the EPERM;
  B. the leader is reaped and orphaned members await launchd: the EPERM turns
     into ESRCH on its own, within milliseconds;
  C. a live member this process may not signal: the EPERM persists.

signal_process_group reaps the leader it was given (A), retries for a bounded
drain window (B), and raises the EPERM that outlives it (C). It returns only
when the signal landed or the group is proven absent (ESRCH); EPERM is never
read as a clean stop.

Copies that cannot import this module (the digest-pinned published-release
harness, the release-shipped MCP quickstart, the self-copying Claude plugin
workflow) must match it statement for
statement; scripts/ci/test_process_group_parity.py holds them to it.
"""

from __future__ import annotations

import os
import subprocess
import time


def signal_process_group(
    pgid: int,
    signum: int,
    leader: subprocess.Popen | None = None,
    drain_seconds: float = 1.0,
) -> None:
    deadline = time.monotonic() + drain_seconds
    while True:
        try:
            os.killpg(pgid, signum)
            return
        except ProcessLookupError:
            return
        except PermissionError:
            if leader is not None:
                leader.poll()
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.01)


def group_absent(pgid: int, wait_seconds: float) -> bool:
    """Bounded absence observation after cleanup; only ESRCH proves absence.

    Unlike signaling, this query never treats delivery as completion. Reuse the
    signaling rule for EPERM drain; only a subsequent ESRCH proves absence.
    The caller must already have reaped its leader and used signal_process_group
    for cleanup. Escaped processes and daemon-side work are outside this claim.
    """
    deadline = time.monotonic() + wait_seconds
    while True:
        try:
            signal_process_group(pgid, 0, drain_seconds=max(0, deadline - time.monotonic()))
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return True
        except OSError:
            return False
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.01)
