# CI Infrastructure

> **Purpose**: Documentation for CI/CD infrastructure, self-hosted runners, health checks, and optimization.
> **Scope**: Describes current CI topology; release version lives in the workspace `Cargo.toml` / git tags, not in this header.

## Overview

Assay uses a hybrid CI infrastructure:
- **GitHub-hosted runners**: Standard CI jobs (build, test, lint)
- **Self-hosted runner**: eBPF/LSM kernel tests (requires privileged access)

## Self-Hosted Runner: `assay-bpf-runner`

### Architecture

```mermaid
flowchart TB
    subgraph GitHub["GitHub Actions"]
        Workflow[Kernel Matrix CI]
        Queue[Job Queue]
    end

    subgraph Local["Local Machine"]
        Manual[Operator]
        HealthCheck[Installed health launcher]
        Schedule[Wake LaunchAgent]
        Wake[Installed wake launcher]
        Hold[Shared maintenance admission]
    end

    subgraph Multipass["Multipass VM"]
        Runner[actions-runner]
        Service[systemd service]
        Cache[Actions Cache]
    end

    Workflow --> Queue
    Queue --> Runner
    Manual --> HealthCheck
    Schedule --> Wake
    HealthCheck --> Hold
    Wake --> Hold
    Hold --> Runner
    Hold --> Cache
    Runner --> Service
```

The host deployment [accepted on 2026-11-28](https://github.com/Rul1an/assay/issues/3032#issuecomment-7247012580)
schedules wake-reconcile only. Health recovery is manual; there is no health cron.
The admission hold applies to both controllers, not to GitHub jobs or guest timers.
See the [installation and acceptance boundary](../reference/runner/host-maintenance-hold.md#source-use-and-installation-boundary)
before configuring another host. This diagram describes that recorded deployment.

### Location

| Component | Path |
|-----------|------|
| Health controller source | `infra/bpf-runner/health_check.sh` (use the installed launcher for host operations) |
| Setup script | `infra/bpf-runner/setup_local_multipass.sh` |
| Register script | `infra/bpf-runner/register_local.sh` |
| VM name | `assay-bpf-runner` |
| Runner directory | `/opt/actions-runner` |
| Runner user | `github-runner` |

### Health Check Features

The health controller provides the following actions when invoked. This feature
list does not mean they run on a schedule on the accepted host:

| Feature | Trigger | Action |
|---------|---------|--------|
| **Stale Job Cleanup** | Jobs >4 hours in queue | Auto-cancel |
| **Superseded Run Cancel** | Multiple runs for same branch | Cancel older runs |
| **PR Priority** | Many PRs waiting, push runs queued | Cancel push runs |
| **Cache Corruption** | "Can't find action.yml" errors | Clear cache, rerun jobs |
| **Runner Offline** | Status != online with queued jobs | Full recovery |
| **Clock Drift** | Time difference >60s | NTP sync |
| **Deleted Registration** | Service installed but GitHub registration removed | Reconfigure runner from fresh token |

### Health Check Commands

Use the installed health launcher with the same environment and state directory as
wake-reconcile. The path below is from the accepted host; it is not a raw source
file or a path created by the VM setup scripts.

```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"
# Full health check (runs all maintenance)
"$health_entry"

# Guest status (may start the VM; subject to maintenance admission)
"$health_entry" --status

# Manual recovery
"$health_entry" --recover

# Queue management
"$health_entry" --cancel-stale        # Cancel jobs >4h old
"$health_entry" --cancel-superseded   # Cancel duplicate runs
"$health_entry" --prioritize-prs      # Cancel push runs for PRs
"$health_entry" --optimize-queue      # All queue optimizations

# Cache management
"$health_entry" --clean-cache         # Remove stale entries
"$health_entry" --clear-cache         # Force clear all cache
"$health_entry" --heal-cache          # Detect + fix + rerun
```

Commands later on this page use the same `health_entry` set above. Recovery,
queue and cache actions mutate state; the acceptance record does not certify
destructive modes or permit them to overlap active work.

### Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `STALE_JOB_HOURS` | 4 | Hours before job considered stale |
| `ACTIONS_CACHE_MAX_AGE_DAYS` | 7 | Days before cache entry is stale |
| `VM_NAME` | assay-bpf-runner | Multipass VM name |
| `RUNNER_NAME` | assay-bpf-runner | GitHub runner name |
| `RUNNER_DIR` | /opt/actions-runner | Runner installation path |
| `GH_TOKEN_FILE` | unset | Optional token file for unattended authentication; configure through the installed environment |

### Scheduler installation

Do not use `health --install-cron` or the raw script's `--install-cron` on the
accepted host, including from its read-only release copy. That command stores the
invoked script's resolved path and writes a raw-source cron entry; it does not
preserve the installed launcher's shared environment and state directory.

The [#3032 acceptance record](https://github.com/Rul1an/assay/issues/3032#issuecomment-7247012580)
keeps health cron absent and wake-reconcile on its existing five-minute LaunchAgent
schedule. A different or additional scheduler needs the
[installation procedure and bounded acceptance](../reference/runner/host-maintenance-hold.md#source-use-and-installation-boundary),
including one explicit tool PATH/interpreter and state directory for both controllers.
Do not copy a cron line from a source checkout or re-enable legacy controllers.

## CI Optimization: Kernel Matrix Skip

### Problem
Changes confined to the workspace `Cargo.toml` and `Cargo.lock` fall outside the eBPF path filter. For a kernel-facing dependency upgrade, obtain the kernel evidence required by that change.

### Solution
The change detector selects the ARM artifact build when an eBPF input changes. On pull requests, lint and change detection run on hosted runners, and the selected build runs on hosted ARM. Self-hosted smoke runs are eligible on a matching push or a manual dispatch with `force_ebpf=true`.

The self-hosted job runs the deny smoke and three monitor tests on the booted kernel. It records the source commit, architecture, kernel release and eBPF object digest. The tests cover exec-probe configuration, the diagnostic for a missing kernel field, and kernel-log delivery with resource release on shutdown. Qualifying another kernel requires running the tests on that kernel.

The workflow defines the path filter in `check-ebpf-changes` and the event condition in `matrix-test`. [Kernel Matrix CI](../../.github/workflows/kernel-matrix.yml)

## Queue Management

### Automatic Cleanup

The health check performs these queue optimizations:

1. **Stale Jobs**: Jobs waiting >4 hours are cancelled (configurable)
2. **Superseded Runs**: When multiple runs exist for the same branch, older ones are cancelled
3. **PR Priority**: When >5 PR runs are waiting, push runs are cancelled

### Manual Queue Operations

```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"
# Guest status (may start the VM; subject to maintenance admission)
"$health_entry" --status

# Cancel all stale jobs
"$health_entry" --cancel-stale

# Cancel superseded (duplicate) runs
"$health_entry" --cancel-superseded

# Prioritize PR runs
"$health_entry" --prioritize-prs

# All optimizations at once
"$health_entry" --optimize-queue
```

### Using GitHub CLI

```bash
# List queued runs
gh run list --repo Rul1an/assay --status queued

# Cancel specific run
gh run cancel <run_id> --repo Rul1an/assay

# Rerun failed jobs
gh run rerun <run_id> --repo Rul1an/assay --failed
```

## Cache Management

### Actions Cache Issues

The `_actions` cache can become corrupted, causing "Can't find action.yml" errors.

**Symptoms:**
```
Error: Can't find 'action.yml', 'action.yaml' or 'Dockerfile' under
'/opt/actions-runner/_work/_actions/actions/checkout/<SHA>'
```

**Auto-Heal Process:**
1. Health check detects failures with this error pattern
2. Clears the entire actions cache
3. Reruns affected jobs

**Manual Fix:**
```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"
# Force clear cache
"$health_entry" --clear-cache

# Or detect + fix + rerun
"$health_entry" --heal-cache
```

### Cache Locations

| Cache | Path | Cleanup |
|-------|------|---------|
| Actions cache | `/opt/actions-runner/_work/_actions/` | Auto (7 days) |
| Rust cache | In workspace | By workflow |
| Docker cache | System | `docker system prune` |

## Runner Recovery

### When Recovery Triggers

- Runner status is "offline" on GitHub
- Queued jobs are waiting
- Runner service is not active
- Runner service logs show fatal registration/session errors

### Recovery Steps

1. **Time Sync**: NTP synchronization (fixes token expiry from clock drift)
2. **Token Generation**: New registration token from GitHub API
3. **Config Cleanup**: Stop service, remove old config
4. **Reconfigure**: Register runner with new token
5. **Start Service**: Install and start systemd service
6. **Verification**: Check runner is online

### Manual Recovery

```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"
# Full recovery
"$health_entry" --recover

# Or step by step in VM:
multipass shell assay-bpf-runner
cd /opt/actions-runner
sudo ./svc.sh stop
sudo ./svc.sh uninstall
./config.sh remove
# Get new token from GitHub
rm -f .runner .credentials .credentials_rsaparams .service .runner_migrated
./config.sh --url https://github.com/Rul1an/assay --token <TOKEN> --labels bpf-lsm,assay-bpf-runner --unattended --replace
sudo ./svc.sh install
sudo ./svc.sh start
```

## Workflows Overview

### `ci.yml` - Main CI
- Runs on: GitHub-hosted (ubuntu, macos, windows)
- Jobs: Build, Test, Clippy, Criterion benches
- Trigger: Push to main, PRs

### `kernel-matrix.yml` - Kernel Tests
- Hosted jobs run lint, detect changes and conditionally build the ARM artifact.
- One self-hosted job exercises the booted runner kernel on eligible push or manual runs.

### `perf_pr.yml` - Performance
- Runs on: GitHub-hosted
- Jobs: Criterion benchmarks with Bencher
- **Note**: `--err` flag removed (alerts are warnings, not failures)

### `assay-security.yml` - Security Validation
- Runs on: GitHub-hosted
- Jobs: Policy validation on the repo itself

## Monitoring

### Status Dashboard

```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"
# Guest status; may start the VM, subject to maintenance admission
"$health_entry" --status

# Output includes:
# - VM state (Running/Stopped)
# - GitHub runner status (online/offline)
# - Service status (active/inactive)
# - Queue stats (queued, in_progress, stale)
# - Cache health
```

### Logs

| Log | Location | Purpose |
|-----|----------|---------|
| Health check | `/tmp/runner-health-check.log` (default `LOG_FILE`) | Controller log; inspect installed configuration for overrides |
| Runner | `/opt/actions-runner/_diag/` | Runner diagnostics |
| Service | `journalctl -u actions.runner.*` | Systemd logs |

### Alerts

When manually invoked in the recorded deployment, the health controller can:
- Recover offline runners
- Clear corrupted caches
- Cancel stale jobs
- Rerun failed jobs due to cache issues

## Troubleshooting

### Runner Not Picking Up Jobs

1. Check guest status: `"$health_entry" --status` (may start the VM; subject to maintenance admission)
2. Verify custom labels match workflow: `bpf-lsm,assay-bpf-runner`
   GitHub also adds read-only labels such as `self-hosted`, `Linux`, and the current architecture.
3. Check runner is online in GitHub Settings > Actions > Runners
4. Run recovery: `"$health_entry" --recover`

### "Can't find action.yml" Errors

1. Clear cache: `"$health_entry" --clear-cache`
2. Rerun failed jobs: `"$health_entry" --heal-cache`

### Jobs Stuck in Queue

1. Check guest status: `"$health_entry" --status` (may start the VM; subject to maintenance admission)
2. Cancel stale jobs: `"$health_entry" --cancel-stale`
3. Check if runner is busy: Only 1 job at a time on self-hosted

### Clock Drift Issues

Symptoms: "Token expired" errors despite recent token

Fix: Health check auto-syncs time, or manually:
```bash
multipass exec assay-bpf-runner -- sudo timedatectl set-ntp true
multipass exec assay-bpf-runner -- sudo systemctl restart systemd-timesyncd
```

## Related Documentation

- [Architecture Diagrams](architecture-diagrams.md) - CI/CD flow diagrams
- [User Flows](user-flows.md) - Flow 2: CI/CD Regression Gate
- [Quick Reference](quick-reference.md) - GitHub Action usage
