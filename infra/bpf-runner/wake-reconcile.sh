#!/bin/bash
set -u

# shellcheck source=infra/bpf-runner/controller-timeout.sh
source "$(dirname "${BASH_SOURCE[0]}")/controller-timeout.sh"

VM_NAME="assay-bpf-runner"
RUNNER_SERVICE="actions.runner.Rul1an-assay.assay-bpf-runner.service"
COMMAND_TIMEOUT_SECONDS=20
START_TIMEOUT_SECONDS=90

log() {
  printf '[%s] %s\n' "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" "$*"
}

main() {
if ! command -v multipass >/dev/null 2>&1; then
  log "multipass is unavailable"
  exit 1
fi

# Wake can race multipassd and network restoration. Retry briefly instead of
# treating that transient as a reason to re-register the runner.
vm_state=""
for _ in 1 2 3 4 5 6; do
  vm_state="$(timeout "$COMMAND_TIMEOUT_SECONDS" multipass list --format json 2>/dev/null \
    | python3 -c 'import json,sys; data=json.load(sys.stdin); print(next((v.get("state", "") for v in data.get("list", []) if v.get("name") == "assay-bpf-runner"), ""))' \
    2>/dev/null || true)"
  [[ -n "$vm_state" ]] && break
  sleep 5
done

if [[ -z "$vm_state" ]]; then
  log "VM $VM_NAME was not found"
  exit 1
fi

if [[ "$vm_state" != "Running" ]]; then
  log "starting VM $VM_NAME (state=$vm_state)"
  timeout "$START_TIMEOUT_SECONDS" multipass start "$VM_NAME" || exit 1
fi

for _ in 1 2 3 4 5 6; do
  timeout "$COMMAND_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- true >/dev/null 2>&1 && break
  sleep 5
done

if ! timeout "$COMMAND_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- true >/dev/null 2>&1; then
  log "VM $VM_NAME did not become reachable"
  exit 1
fi

if ! service_exists="$(timeout "$COMMAND_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- \
  bash -lc "units=\$(systemctl list-unit-files --no-legend '$RUNNER_SERVICE') || exit 1
    if printf '%s\\n' \"\$units\" | grep -q '^$RUNNER_SERVICE '; then echo yes; else echo no; fi")"; then
  log "could not inspect runner service state"
  exit 1
fi

if [[ "$service_exists" != "yes" ]]; then
  log "runner service is missing; reinstalling it from the existing registration"
  timeout "$START_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- bash -lc "
    set -euo pipefail
    cd /opt/actions-runner
    test -s .runner
    test -s .credentials
    sudo ./svc.sh install github-runner
    sudo systemctl daemon-reload
  " || exit 1
fi

if ! timeout "$COMMAND_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- sudo systemctl is-active --quiet "$RUNNER_SERVICE"; then
  log "starting runner service $RUNNER_SERVICE"
  timeout "$START_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- \
    sudo systemctl enable --now "$RUNNER_SERVICE" || exit 1
fi

# systemd owns Runner.Listener and reports the service active only after its
# start succeeds. GitHub registration remains the scheduled monitor's concern.
log "runner service is active"

}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  case "${1:-}" in
    --help|-h) echo "Usage: $0 (maintenance state must be initialized first)" ;;
    *) exec python3 "$(dirname "${BASH_SOURCE[0]}")/maintenance.py" controller wake "$@" ;;
  esac
fi
