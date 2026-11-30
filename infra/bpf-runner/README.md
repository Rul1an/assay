# BPF-LSM Runner (Multipass / self-hosted)

Setup and maintenance for the GitHub Actions self-hosted runner used by Kernel Matrix CI (eBPF/LSM tests).

## Quick start

- **New VM (Mac):** `./setup_local_multipass.sh` then register the runner (see script output).
- **Cloud/VM:** `./setup.sh` (requires `GITHUB_TOKEN`, `RUNNER_NAME`, `REPO_URL`).
- **Host controllers:** follow the [maintenance-hold installation boundary](../../docs/reference/runner/host-maintenance-hold.md#source-use-and-installation-boundary) before enabling a scheduler. Use the installed launchers, which select one environment and state directory.
- **Recorded deployment (2026-11-28):** wake-reconcile runs every five minutes; health checks are manual and no health cron is installed. This is the bounded acceptance in [#3032](https://github.com/Rul1an/assay/issues/3032#issuecomment-7247012580), not a promise that either setup script installs these host controllers.

## Runner download pin

Both `setup.sh` and `register_local.sh` use the version and SHA-256 checksums in
[`actions-runner.sh`](actions-runner.sh). Keep this file alongside the installers.
The local registration script embeds that same helper in its guest payload.
New downloads select Linux x64 for `amd64` or Linux arm64 for `arm64`, reject
other architectures, verify the archive before extraction, and check the extracted
listener's version before registration can continue.

This pin governs downloads performed by these scripts. It does not assert the
version of an already installed runner or disable GitHub's runner auto-update.
The synthetic CI test exercises both download blocks with local fixture archives;
it does not provision a VM or test registration, services or updater behaviour.

## Health checks and manual recovery

When invoked, the health controller checks the runner and attempts recovery from
common failures. It is manual in the recorded deployment.
Recovery re-registers the runner, which stops its service; it therefore refuses while the
GitHub API reports the runner busy, while a `Runner.Worker` process exists in the guest, or
when that guest probe fails or times out. `require_guest_quiescence` refuses unless the guest
probe returns exactly 1, so a hung `Runner.Worker` or a broken `multipass exec` keeps
recovery refused. Manual remediation:
`multipass exec assay-bpf-runner -- sudo systemctl status 'actions.runner*'` ;
`pgrep -a Runner.Worker` ; then restart the unit or the VM by hand. The "offline with queued
jobs" trigger counts only waiting jobs that require the `assay-bpf-runner` label, not every
queued run in the repository (#2985). `--recover` is subject to the same refusals.

Use the installed health launcher, not a source copy in a checkout. The path below
is the one recorded for the accepted host; other installations must use their own
launcher and shared configuration.

```bash
health_entry="$HOME/.local/libexec/assay-bpf-runner/health_check.sh"

# Guest status (may start a stopped VM; subject to maintenance admission)
"$health_entry" --status

# Manual health check
"$health_entry"

# Recovery (subject to the busy/Worker refusals above)
"$health_entry" --recover
```

Do not run `health --install-cron` or a raw `health_check.sh --install-cron`
on this installed configuration, even from its read-only release directory.
The source installer records the raw script's path, not the launcher's shared
environment and state selection. Adding a health schedule requires separate
installation and acceptance; it is not a quick-start step.

**What it monitors:**
- VM running state (starts if stopped)
- Runner online status at GitHub
- Runner service status in VM
- Queued jobs waiting for the runner
- Assay CLI release drift on the VM (`assay` in PATH must match the latest GitHub release)

**What it auto-fixes:**
- VM clock drift (NTP sync) — most common cause of "token expired"
- Expired registration tokens (generates new token via `gh` CLI)
- Deleted runner registrations on GitHub (fresh config + service reinstall)
- Stopped services (restarts runner service)
- Stale configuration (full reconfiguration if needed)
- Stale Assay CLI binary (runs `/usr/local/sbin/update-assay-latest` and verifies the runner user sees the latest version)
- Stale and superseded queued runs (cancels stale or duplicate queued runs; skips runs without jobs that cannot be cancelled)

**Label contract:**
- Configure only the custom labels: `bpf-lsm,assay-bpf-runner`
- GitHub adds read-only labels such as `self-hosted`, `Linux`, and the current architecture automatically

**GitHub Actions backup:** A workflow (`runner-health.yml`) runs every six hours (`cron: '0 */6 * * *'`) and creates a GitHub issue only when the runner is unavailable with queued jobs that require the `assay-bpf-runner` label, or when the monitor cannot classify that label-specific queue. It cannot detect the canceled → exit 0 → inactive shape (#2985 C15): a canceled job whose runner process then exits 0 and leaves the service inactive still looks quiet to this monitor. Kernel Matrix cleanup jobs also use per-ref concurrency so stale self-hosted cleanup work does not keep piling up while the runner is offline.

## "No space left on device" (Kernel Matrix CI)

If the **Monitor on the booted runner kernel** job fails with `Error: No space left on device`, the runner VM is out of disk. The error often appears at **"Prepare workflow directory"** or **"Download action repository"** — i.e. *before* any job step runs, so in-workflow cleanup cannot run. You must free space from the host or inside the VM.

**Fix: free space on the VM**

Before either cleanup below, establish an active [maintenance hold](../../docs/reference/runner/host-maintenance-hold.md)
using the installed controller's state directory, prevent new jobs from reaching
the runner, and verify that no `Runner.Worker` or other build is active. The hold
alone does not drain a Worker or block GitHub jobs or guest cron tasks. Stop the
runner service after its current work finishes, keep it stopped during cleanup,
and resume it and the controllers only after maintenance is complete. These
commands remove shared caches and must not overlap a job.

For the `/opt/actions-runner` installation used by these setup scripts, stop the
registered service from the host after current work finishes:

```bash
multipass exec assay-bpf-runner -- sudo bash -c 'cd /opt/actions-runner && ./svc.sh stop'
```

Confirm it stopped before continuing. If the runner was installed elsewhere, use
its actual installation directory. These are the runner's standard
[service-management commands](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/configure-the-application).

1. **From the host (Multipass VM name `assay-bpf-runner`):**
   ```bash
   multipass exec assay-bpf-runner -- sudo bash -s < infra/bpf-runner/free_disk.sh
   ```
   If the error was at "Prepare workflow directory", the runner needs space to create the job dir and download actions. Re-run the failed workflow only after completing maintenance and resuming the service below.

2. **If still full:** Under the same hold, with the service stopped and no active builds, wipe the runner work directory:
   ```bash
   multipass exec assay-bpf-runner -- sudo rm -rf /opt/actions-runner/_work/*
   ```
3. **New VMs:** In `setup_local_multipass.sh` the default is `VM_DISK="30G"`. Increase to e.g. `40G` if you still hit "No space left" after cleanup.

After cleanup and any obsolete-cron removal are complete, start the registered
service, then resume the controllers using the hold's generation token:

```bash
multipass exec assay-bpf-runner -- sudo bash -c 'cd /opt/actions-runner && ./svc.sh start'
```

**Automatic cleanup (within runner jobs):**

- **Workflow:** A job `Free disk (before matrix)` runs on the self-hosted runner before each Kernel Matrix job and frees Docker/APT/runner caches. So every run starts with a cleanup.
- **Delegated proof:** `runner-spike-delegated.yml` also cleans up within the job.
  Both workflows serialize self-hosted work using `assay-bpf-runner-host`.
- **New setups:** `./setup.sh` and `./setup_local_multipass.sh` copy `free_disk.sh`
  for manual recovery but do not install a cleanup cron. An hourly task could
  remove `_work/_temp`, `_tool` or `_actions` while a job is using them.
- **Existing VMs:** Re-running setup does not remove old cron entries. During a
  maintenance hold, inspect root's and the provisioning user's crontabs and remove
  only the obsolete `free_disk.sh` entry, preserving other entries. Older direct
  setup installed it as root; Multipass setup used the default guest user. Do not
  add an independent cleanup cron. These source changes do not establish the
  installed VM's cron state.

## Assay CLI freshness on the VM

New runner setups install `/usr/local/sbin/update-assay-latest` plus the
`assay-update.timer` systemd timer. The timer checks hourly for the latest
`Rul1an/assay` release, verifies the release asset checksum, and replaces the
global `/usr/local/bin/assay` binary atomically.

For an **existing** Multipass VM, install or refresh the updater once from the
host:

```bash
multipass exec assay-bpf-runner -- sudo tee /usr/local/sbin/update-assay-latest < infra/bpf-runner/update_assay_latest.sh >/dev/null
multipass exec assay-bpf-runner -- sudo chmod +x /usr/local/sbin/update-assay-latest
multipass exec assay-bpf-runner -- sudo tee /etc/systemd/system/assay-update.service < infra/bpf-runner/assay-update.service >/dev/null
multipass exec assay-bpf-runner -- sudo tee /etc/systemd/system/assay-update.timer < infra/bpf-runner/assay-update.timer >/dev/null
multipass exec assay-bpf-runner -- sudo systemctl daemon-reload
multipass exec assay-bpf-runner -- sudo systemctl enable --now assay-update.timer
multipass exec assay-bpf-runner -- sudo /usr/local/sbin/update-assay-latest
```

## Files

| File | Purpose |
|------|---------|
| `cloud-init.yaml` | VM provisioning (packages, Rust, BPF LSM kernel params). |
| `setup_local_multipass.sh` | Create/start Multipass VM (Mac). |
| `setup.sh` | Full runner setup on Ubuntu (cloud or existing VM). |
| `register_local.sh` | Register/update runner using a token. |
| `health_check.sh` | Health monitoring and recovery source; invoke through the installed shared-environment launcher. |
| `free_disk.sh` | Free disk on the runner VM (run when you see "No space left on device"). |
| `update_assay_latest.sh` | Install/update the latest released Assay CLI on the runner VM. |
| `assay-update.service` / `assay-update.timer` | systemd unit and hourly timer for Assay CLI freshness. |
