# Shared host maintenance hold (#3032)

Status: source implementation merged; installed with bounded operational acceptance
on one host on 2026-11-28. [Acceptance record](https://github.com/Rul1an/assay/issues/3032#issuecomment-7247012580):
merge `6a0559dcef9cdbded0fd7329a78cdf2f84029f00` (#3689), reviewed head
`780391853c5f5cb0ce25079c131f994f2c1d9d7e`. #3032 is closed. This is a dated
installation record, not a live health check or acceptance of other hosts.

The installed controllers use a versioned, read-only source copy and shared launchers.
Wake-reconcile retains its five-minute LaunchAgent schedule; health checks are manual
and health cron remains absent. The accepted state directory is
`$HOME/.local/share/assay-bpf-runner/maintenance`, because the default directory was
not writable on that host. Use its installed operator entry,
`$HOME/.local/bin/assay-runner-maintenance`, and its local
`$HOME/.local/libexec/assay-bpf-runner/MAINTENANCE.md` procedure. These paths are
recorded deployment choices, not universal defaults.

Acceptance covered hold/refusal/renew/resume, shared configuration and hashes,
normal controller completion and a scheduled wake tick. It did not test host
restart, power loss, stopped-VM recovery, daemon crash, guest drain or destructive
health modes. Guest timers, AEE and database work were outside acceptance.
The procedure and source contracts below retain those limits.

## Intent and alternatives

Prevent the health controller and wake-reconcile from undoing an intentional
operator pause. Use one Python standard-library owner with a persistent
`fcntl.flock` and a small durable state file. Independent mkdir/lockf locks cannot
establish one barrier; manual unloading remains an interim procedure, not the
proposed recorded hold. A daemon, database, queue or runner platform is unnecessary.
The implementation uses the shared owner; this note is not deployment approval
for another host or a changed installation.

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
installation initializes a hold with the old controllers disabled.

All reads/transitions occur under the same lock. Controllers attempt it without
waiting; operators wait for a finite configured interval. Busy is a refusal,
not success. Same-directory atomic writes fsync the new file and directory before
acknowledgment or launch. Failure to persist means no acknowledgment and no launch.
On Darwin, each fsync is followed by `F_FULLFSYNC`; an unavailable or failed full
flush refuses the operation. This requests the platform's persistence barrier,
not a measured guarantee against every hardware or power failure.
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
These were the source-delivery criteria. The dated acceptance above closes #3032
for the recorded host; it does not reopen #2985 or claim to fix its past incidents.

## Sources checked on 2026-11-28

- [Python flock interface](https://docs.python.org/3/library/fcntl.html#fcntl.flock).
- [GNU timeout creates its own process group](https://github.com/coreutils/coreutils/blob/v9.5/src/timeout.c#L483-L488).
- [Multipass exec may start an instance](https://github.com/canonical/multipass/blob/v1.17.2/src/client/cli/cmd/exec.cpp#L112-L117).
- [Apple fsync and F_FULLFSYNC semantics](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html).

These references establish source properties, not measurements of an installed
VM; installation evidence is linked in the status above. Existing helpers use postponed annotations; no Python
3.9 incompatibility is inferred from their annotations. Install-time interpreter
acceptance must be measured with the actual selected interpreter.

## Source use and installation boundary

The fixed entry points are `infra/bpf-runner/health_check.sh` and
`infra/bpf-runner/wake-reconcile.sh`. Direct invocation delegates to
`maintenance.py`; it launches the selected controller's sourced `main` under the
shared supervisor. There is no environment variable or run-token option that
bypasses admission. Sourcing shell functions remains the existing test seam and
is not a security boundary against the host owner. Queue-only health modes also
use admission, keeping one direct entry path. `--help` does not read guest state.

Source-level operator interface (no VM is started by these commands). For the
accepted host, use `"$HOME/.local/bin/assay-runner-maintenance"` in place of
`python3 infra/bpf-runner/maintenance.py`: the launcher selects its installed
interpreter and non-default state directory. Do not operate a different state
file by calling the raw source with defaults.

```bash
python3 infra/bpf-runner/maintenance.py status
python3 infra/bpf-runner/maintenance.py --wait-seconds 10 pause --ttl 3600 --reason maintenance
python3 infra/bpf-runner/maintenance.py renew GENERATION_FROM_PAUSE --ttl 3600
python3 infra/bpf-runner/maintenance.py resume GENERATION_FROM_PAUSE
```

Commands print JSON. Pause/renew accept a positive TTL up to seven days; lock wait
is 0–60 seconds. Busy exits 75; invalid/held/uncertain state refuses execution
with 78. A controller's ordinary exit status is preserved, including 124/125;
termination kind and group absence are logged separately. A retained marker is
never cleared by ordinary operator commands. Status reports `blocked` for it,
without claiming whether guest work still exists.

Both controllers use the same `controller-timeout.sh` function for GNU
`timeout --foreground`. Eight existing health `multipass exec` sites and host
network calls have only the outer deadline; this change adds no per-call limit
to those sites. The outer default is 900 seconds, configurable to at most 3600
with `ASSAY_RUNNER_DEADLINE_SECONDS`; cleanup observation defaults to 5 seconds,
at most 30 with `ASSAY_RUNNER_CLEANUP_SECONDS`. Kernel/filesystem stalls, escaped
processes and daemon-side work remain outside that bound.
The 900-second default deliberately caps the entire invocation: a slow recovery
can exceed it even while making progress, since its individual limits sum to more
than 900 seconds. That retains the marker and requires explicit recovery. The
installation acceptance must choose a suitable bound within the stated maximum.

Installation is separate: disable both old schedulers and establish quiescence,
then copy the controllers, `maintenance.py`, `controller-timeout.sh`,
`scripts/precommit/run-with-timeout.py` and `scripts/ci/lib/process_group.py`
with their repository-relative layout. Use one explicit tool PATH/interpreter
for both schedulers; verify the actual Python, GNU `timeout --foreground` and
Multipass dependencies during that maintenance window. Do not symlink these files
to a mutable checkout. Record copied hashes and the selected interpreter.

Only then initialize the absent state, explicitly acknowledging the disabled
controllers, for example `maintenance.py init --controllers-disabled --mode hold
--ttl 3600 --reason installation`. Initialization refuses any existing state.
The `--controllers-disabled` flag records operator acknowledgment; it does not
inspect or disable schedulers itself.
Recovery first retains the prior state/logs under disabled schedulers and verifies
quiescence before moving the old state aside; it never deletes/replaces the lock
inode. Then initialize a hold, verify the installed pause/refusal/resume sequence,
and only enable the controllers after acceptance. These remain installation
requirements for another host or a replacement deployment; the dated #3032 record
above documents their bounded acceptance on one host.

Do not use the health controller's `--install-cron` on that installed deployment.
It resolves the raw script path and writes that into cron, even when called through
a launcher or from a read-only release copy. The resulting entry does not preserve
the launcher's shared environment. Keep the accepted manual-health/wake-only
schedule until a separately reviewed installation and acceptance changes it.
