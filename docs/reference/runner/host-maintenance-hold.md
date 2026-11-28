# Shared host maintenance hold (#3032)

Status: proposed source design, not implemented or installed. Revised after
Claude and independent read-only review, 2026-11-28. Source base:
`700deb4741f3edca9cf7cd4d1af60dc79676cb7c` (#3686).

## Intent and alternatives

Prevent the health controller and wake-reconcile from undoing an intentional
operator pause. Use one Python standard-library owner with a persistent
`fcntl.flock` and a small durable state file. Independent mkdir/lockf locks cannot
establish one barrier; manual unloading remains an interim procedure, not the
proposed recorded hold. A daemon, database, queue or runner platform is unnecessary.
Codex recommends the shared owner; this note is not deployment approval.

A pause acknowledgment covers subsequent controller mutations until expiry or
resume. It does not stop a VM, drain a Worker, block guest timers, cancel work
already accepted by multipassd or establish a security boundary against the host
owner/root or direct bypasses. A lock becoming free is not cleanup evidence.

## One owner and one state

Bring wake-reconcile under `infra/bpf-runner/`. Both entry points delegate their
whole guest-touching invocation to the same owner before doing any guest work,
including `--status`, recovery and cache operations. Even `multipass exec` with a
read-only guest command may start a stopped instance. Only help and host-only
maintenance status bypass guest execution. No operator arbitrary-command bypass
under a hold is added in this slice.

Both installed controllers use one configured absolute state directory per UID/VM,
default `$HOME/.local/state/assay-bpf-runner`. No TMPDIR-based names. The directory
is owned by that UID with mode 0700; regular lock/state files are 0600. Refuse unsafe
ownership/modes, symlinks, unreadable files, unknown versions, duplicate JSON keys,
wrong field types and state larger than 16 KiB. This is a single-host local-filesystem
contract, not a distributed lock or a bound on unresponsive kernel/filesystem I/O.

`control.lock` is never removed or replaced. `state.json` contains version,
generation token, mode `ready` or `hold`, reason, hold UTC expiry, and optional
`in_flight` with a distinct run token, controller name and start time. A retained
`in_flight` means blocked when no live owner holds the lock. Do not infer liveness
from a persisted PID or reclaim by age. Missing state refuses admission; explicit
installation initializes ready state with the old controllers disabled.

All reads/transitions occur under the same lock. Controllers attempt it without
waiting; operators wait for a finite configured interval. Busy is a refusal,
not success. Same-directory atomic writes fsync the new file and directory before
acknowledgment or launch. Failure to persist means no acknowledgment and no launch.
Expiry uses the host wall clock; manual clock changes can alter hold duration and
are explicitly outside its guarantee.

## State transitions

| Operation | Required state and effect |
| --- | --- |
| pause | Valid state, no in-flight marker; write new hold generation and bounded positive TTL. No success while lock is busy or state is uncertain. |
| renew | Matching hold generation, no marker; write new expiry. An expired hold may be renewed if its token still matches; this does not undo work admitted before renewal. |
| resume | Matching hold generation, no marker; write ready with a fresh generation. Does not start anything. |
| status | Bounded lock/read, host only; show ready, active/expired hold, busy or blocked/unknown. Never infer guest health. |
| controller | Ready or expired hold, no marker; persist own in-flight marker before launching any code. Keep expired hold fields unchanged. |
| completion | Clear only the matching run marker after the completion conditions below. Otherwise retain it and diagnostics. |

A pause/renew/resume never erases or overwrites an in-flight marker. Hold expiry
never clears it. Uncertain supervisor/completion failure after launch blocks future invocations even
if flock is released. Interrupted writes leave either prior valid state or the
new state; no crash rollback of an acknowledged hold is an accepted success.

Recovery from missing/corrupt state or a retained marker is an explicit maintenance
procedure, not `resume` or `clear-corrupt`: disable both schedulers, retain the old
state/logs, establish that old controller work is quiescent, then reinitialize a
hold under the lock. Do not silently turn uncertainty into ready. The deployment
step must document and verify that procedure before enabling the controllers.

## Bounded execution prerequisite

Reuse the process-group signaling rule in `scripts/ci/lib/process_group.py` and
the supervisor in `scripts/precommit/run-with-timeout.py`. The existing wrapper
alone is insufficient: nested GNU timeout creates separate groups, its numeric
status can also be a child's own status, and successful signal delivery is not
proof of group absence. Do not advertise those stronger guarantees as delivered.

The source implementation must keep the admitted local command chain in its owned
process group (no nested detaching timeout, setsid or background launcher) and use
a finite outer deadline with TERM/KILL escalation. Existing individual deadlines
may remain only in a non-detaching composition covered by the same synthetic test.
All known call sites in both controllers must be audited, including subprocesses.
Escaped processes and daemon-side operations remain outside the cleanup claim.

Marker clearing requires: normal controller completion (including a reported nonzero result), leader reaped, and bounded
observation that the owned process group is absent (ESRCH). Signal delivery alone
is insufficient; EPERM and an expired cleanup wait retain the marker. Timeout, interruption, supervisor error or unavailable completion evidence retain
it. A normal exit 1 must not demand manual recovery merely for being nonzero.
The internal supervisor result distinguishes termination kind, actual child
status and observed group absence; do not guess from numeric 124/125 or 0..123.
Diagnostics preserve the child result and supervisor outcome separately.

The supervisor must expose the group-completion result separately from the child
status, reusing the single signaling rule rather than copying it. Preserve its
existing pre-push CLI behavior. Missing dependencies or completion evidence refuse
marker clearing. An inherited lock fd may extend ownership while the supervisor
lives, but a durable marker still handles owner or supervisor death.

## Test and delivery contract

Before implementing production changes, fail synthetic tests on the existing
composition. No real VM, SSH, Docker or active scheduler configuration is involved.

- Both real controller entry points use the same owner; their fake mutations never
  overlap and are absent after pause acknowledgment. Include `exec`/`--status`.
- Missing/corrupt/oversized/unsafe state gives zero launches; valid ready does launch.
- Pause races a controller; expiry races renew; stale resume cannot clear a new hold.
- Owner/supervisor SIGKILL before and after launch leaves a blocking marker.
- Nested timeout with a TERM-ignoring child, leader-first exit and EPERM show why
  wrapper-only cleanup cannot clear the marker. The fixed composition must pass.
- Timeout, interruption, missing supervisor and missing completion data stay blocked.
  Normal child exits 0/1/124/125 are distinguished from supervisor outcomes; only normal
  completion with proven group absence clears its own marker.
- Interrupted/durability-failed state writes never acknowledge a pause or launch work.

First deliver and review this note. Then implement the bounded composition and
state transitions with Linux and macOS synthetic verification and independent
exact-head review. Installation, interpreter/dependency verification and actual
pause/resume acceptance are a separate controlled step. No mixed lockf/Python
interop, disk-floor redesign or guest drain is required for this source slice.
Leaves #3032 open; it does not reopen closed #2985 or claim to fix its past incidents.

## Sources checked on 2026-11-28

- [Python flock interface](https://docs.python.org/3/library/fcntl.html#fcntl.flock).
- [GNU timeout creates its own process group](https://github.com/coreutils/coreutils/blob/v9.5/src/timeout.c#L483-L488).
- [Multipass exec may start an instance](https://github.com/canonical/multipass/blob/v1.17.2/src/client/cli/cmd/exec.cpp#L112-L117).

These are source properties, not measurements of the installed VM or a completed
maintenance implementation. Existing helpers use postponed annotations; no Python
3.9 incompatibility is inferred from their annotations. Install-time interpreter
acceptance must be measured with the actual selected interpreter.
