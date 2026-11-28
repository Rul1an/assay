#!/bin/bash
# ==============================================================================
# Self-Hosted Runner Health Check & Auto-Recovery
#
# Checks if the runner is online and auto-recovers if:
# - Runner is offline
# - Token expired (clock drift)
# - Service not running
#
# USAGE:
#   # Manual run
#   ./health_check.sh
#
#   # Install as cron (every 5 minutes)
#   ./health_check.sh --install-cron
#
# REQUIREMENTS:
#   - gh CLI authenticated with repo admin access
#   - multipass installed and VM running
#   - GITHUB_TOKEN or gh auth login
#
# ==============================================================================
set -euo pipefail

# Keep nested deadlines in the outer maintenance owner's process group.
# shellcheck source=infra/bpf-runner/controller-timeout.sh
source "$(dirname "${BASH_SOURCE[0]}")/controller-timeout.sh"

# Configuration
VM_NAME="${VM_NAME:-assay-bpf-runner}"
REPO="${REPO:-Rul1an/assay}"
RUNNER_NAME="${RUNNER_NAME:-assay-bpf-runner}"
RUNNER_DIR="${RUNNER_DIR:-/opt/actions-runner}"
RUNNER_USER="${RUNNER_USER:-github-runner}"
RUNNER_LABELS="${RUNNER_LABELS:-bpf-lsm,assay-bpf-runner}"
GH_TOKEN_FILE="${GH_TOKEN_FILE:-${GITHUB_TOKEN_FILE:-}}"
LOG_FILE="${LOG_FILE:-/tmp/runner-health-check.log}"
MAX_LOG_SIZE=1048576  # 1MB
RUNNER_FATAL_PATTERNS="${RUNNER_FATAL_PATTERNS:-registration has been deleted from the server|Failed to create a session|token expired|Authentication failed}"
ASSAY_UPDATE_SCRIPT="${ASSAY_UPDATE_SCRIPT:-/usr/local/sbin/update-assay-latest}"
MULTIPASS_RECOVERY_TIMEOUT_SECONDS="${MULTIPASS_RECOVERY_TIMEOUT_SECONDS:-60}"
MULTIPASS_START_TIMEOUT_SECONDS="${MULTIPASS_START_TIMEOUT_SECONDS:-120}"
RUNNER_CONFIG_TIMEOUT_SECONDS="${RUNNER_CONFIG_TIMEOUT_SECONDS:-120}"
HEALTH_CHECK_LOCK_FILE="${HEALTH_CHECK_LOCK_FILE:-/tmp/assay-bpf-runner-health.lock}"

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

log() {
    local level="$1"
    shift
    local msg="$*"
    local timestamp
    timestamp=$(date '+%Y-%m-%d %H:%M:%S')
    echo -e "[$timestamp] [$level] $msg" | tee -a "$LOG_FILE"
}

log_info()  { log "INFO" "$*"; }
log_warn()  { log "${YELLOW}WARN${NC}" "$*"; }
log_error() { log "${RED}ERROR${NC}" "$*"; }
log_ok()    { log "${GREEN}OK${NC}" "$*"; }

# Rotate log if too large
rotate_log() {
    if [[ -f "$LOG_FILE" ]] && [[ $(stat -f%z "$LOG_FILE" 2>/dev/null || stat -c%s "$LOG_FILE" 2>/dev/null) -gt $MAX_LOG_SIZE ]]; then
        mv "$LOG_FILE" "${LOG_FILE}.old"
        log_info "Log rotated"
    fi
}

# Check if gh CLI is available and authenticated
check_gh_auth() {
    # Try common gh locations for cron compatibility
    local gh_cmd=""
    for path in gh /opt/homebrew/bin/gh /usr/local/bin/gh /usr/bin/gh; do
        if command -v "$path" &>/dev/null; then
            gh_cmd="$path"
            break
        fi
    done

    if [[ -z "$gh_cmd" ]]; then
        log_error "gh CLI not found. Install with: brew install gh"
        return 1
    fi

    # Export GH path for use in other functions
    export GH_CMD="$gh_cmd"

    if [[ -z "${GH_TOKEN:-}" ]] && [[ -n "$GH_TOKEN_FILE" ]] && [[ -r "$GH_TOKEN_FILE" ]]; then
        export GH_TOKEN
        GH_TOKEN=$(tr -d '\r\n' < "$GH_TOKEN_FILE")
    fi

    if [[ -n "${GH_TOKEN:-}" ]]; then
        if ! $gh_cmd api user &>/dev/null; then
            log_error "gh CLI token auth failed. Refresh GH_TOKEN or GH_TOKEN_FILE."
            return 1
        fi
        return 0
    fi

    if ! $gh_cmd auth status &>/dev/null; then
        log_error "gh CLI not authenticated. Run: gh auth login or set GH_TOKEN_FILE."
        return 1
    fi
    return 0
}

# Check if multipass VM is running
check_vm_running() {
    if ! command -v multipass &>/dev/null; then
        log_error "multipass not found"
        return 1
    fi

    local state info
    if ! info=$(timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass info "$VM_NAME" 2>/dev/null); then
        log_error "Could not read VM '$VM_NAME' state (timeout ${MULTIPASS_RECOVERY_TIMEOUT_SECONDS}s)"
        return 1
    fi
    state=$(printf '%s\n' "$info" | grep -E "^State:" | awk '{print $2}' || echo "NotFound")

    if [[ "$state" != "Running" ]]; then
        log_warn "VM '$VM_NAME' is not running (state: $state)"
        if [[ "$state" == "Stopped" ]] || [[ "$state" == "Suspended" ]]; then
            log_info "Starting VM..."
            if ! timeout "$MULTIPASS_START_TIMEOUT_SECONDS" multipass start "$VM_NAME"; then
                log_error "Could not start VM '$VM_NAME' (timeout ${MULTIPASS_START_TIMEOUT_SECONDS}s)"
                return 1
            fi
            sleep 10
            return 0
        fi
        return 1
    fi
    return 0
}

latest_assay_tag() {
    local tag
    tag=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" |
        jq -r '.tag_name // empty' 2>/dev/null) || return 1
    if [[ ! "$tag" =~ ^v[0-9]+[.][0-9]+[.][0-9]+$ ]]; then
        echo "latest Assay release is not a stable software tag: $tag" >&2
        return 1
    fi
    printf '%s\n' "$tag"
}

runner_user_assay_version() {
    # shellcheck disable=SC2016 # awk expansion must happen inside the VM shell.
    multipass exec "$VM_NAME" -- sudo -u "$RUNNER_USER" bash -lc \
        'command -v assay >/dev/null 2>&1 && assay --version | awk "{print \$2}"' 2>/dev/null || true
}

ensure_assay_cli_current() {
    local latest_tag latest_version current_version update_output
    if ! latest_tag=$(latest_assay_tag); then
        log_error "Could not determine a stable latest Assay release for $REPO"
        return 1
    fi

    if [[ -z "$latest_tag" || "$latest_tag" == "null" ]]; then
        log_error "Could not determine latest Assay release for $REPO"
        return 1
    fi
    latest_version="${latest_tag#v}"

    log_info "Checking Assay CLI freshness on VM (latest: $latest_tag)..."

    update_output=$(multipass exec "$VM_NAME" -- bash -lc "
        set -euo pipefail
        if [ ! -x '$ASSAY_UPDATE_SCRIPT' ]; then
            echo 'missing updater: $ASSAY_UPDATE_SCRIPT' >&2
            exit 42
        fi
        sudo '$ASSAY_UPDATE_SCRIPT'
    " 2>&1) || {
        log_error "Assay CLI updater failed: $update_output"
        return 1
    }
    log_info "$update_output"

    current_version=$(runner_user_assay_version)
    if [[ "$current_version" != "$latest_version" ]]; then
        log_error "Assay CLI drift detected: runner user sees '${current_version:-missing}', expected '$latest_version'"
        return 1
    fi

    log_ok "Assay CLI current for runner user: $current_version"
    return 0
}

# Queued demand means a waiting job that requires this runner's label. A
# repository-wide queued-run count also fires on hosted backlog, and that count
# was one half of the #2985 teardowns. The waiting-status set and --paginate
# jobs walk mirror scripts/ci/check-runner-health.sh; the two scripts cannot
# share a file because this one is installed on the host as a single file.
REQUIRED_RUNNER_LABEL="${REQUIRED_RUNNER_LABEL:-assay-bpf-runner}"

check_queued_jobs() {
    local gh="${GH_CMD:-gh}"
    local run_ids run_id matching

    if ! run_ids=$($gh api --paginate "repos/$REPO/actions/runs?status=queued&per_page=100" 2>/dev/null \
        | jq -r '.workflow_runs[]? | .id | select(type == "number")' 2>/dev/null); then
        return 1
    fi
    [[ -n "$run_ids" ]] || return 1

    for run_id in $run_ids; do
        # shellcheck disable=SC2016 # jq --arg binding, not shell expansion.
        # -s slurps page documents; removing it silently reads zero demand even on one page.
        matching=$($gh api --paginate "repos/$REPO/actions/runs/${run_id}/jobs?filter=latest&per_page=100" 2>/dev/null \
            | jq -s -r --arg label "$REQUIRED_RUNNER_LABEL" '
                [.[].jobs[]?
                 | select((.status == "queued" or .status == "waiting"
                           or .status == "pending" or .status == "requested")
                          and ((.labels // []) | index($label)))]
                | length' 2>/dev/null) || matching=""
        if [[ "$matching" =~ ^[0-9]+$ && "$matching" -gt 0 ]]; then
            log_info "Found $matching queued job(s) requiring label $REQUIRED_RUNNER_LABEL in run $run_id"
            return 0
        fi
    done
    return 1
}

# ==============================================================================
# Queue Management (prevents stale job buildup)
# ==============================================================================

STALE_JOB_HOURS="${STALE_JOB_HOURS:-4}"

# Check if a workflow run has any jobs.
# Returns 1 if total_count is confirmed 0 (job-less run, cannot be cancelled).
# Returns 0 if jobs exist or if the count could not be determined (fallback to attempting cancel).
run_has_jobs() {
    local run_id="$1"
    local gh="${GH_CMD:-gh}"
    local job_count
    job_count=$($gh api "repos/$REPO/actions/runs/${run_id}/jobs?per_page=1" --jq .total_count 2>/dev/null || echo "")
    if [[ "$job_count" =~ ^[0-9]+$ && "$job_count" -eq 0 ]]; then
        return 1
    fi
    return 0
}

# Cancel stale queued jobs (older than STALE_JOB_HOURS)
cancel_stale_jobs() {
    local gh="${GH_CMD:-gh}"
    local cutoff_time
    cutoff_time=$(date -u -v-"${STALE_JOB_HOURS}"H '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || \
                  date -u -d "${STALE_JOB_HOURS} hours ago" '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || echo "")

    if [[ -z "$cutoff_time" ]]; then
        log_warn "Could not calculate cutoff time for stale jobs"
        return 1
    fi

    log_info "Checking for stale queued jobs (older than ${STALE_JOB_HOURS} hours)..."

    local stale_jobs
    if ! stale_jobs=$($gh run list --repo "$REPO" --status queued --limit 50 --json databaseId,createdAt 2>/dev/null | \
        require_json_array | \
        jq -r --arg cutoff "$cutoff_time" '.[] | select(.createdAt < $cutoff) | .databaseId'); then
        log_warn "Could not enumerate stale queued jobs"
        return 1
    fi

    if [[ -z "$stale_jobs" ]]; then
        log_info "No stale jobs found"
        return 0
    fi

    local request_count=0
    local failed=0
    local skipped_ids=()
    local run_id
    for run_id in $stale_jobs; do
        if ! run_has_jobs "$run_id"; then
            skipped_ids+=("$run_id")
            continue
        fi

        if $gh run cancel "$run_id" --repo "$REPO" >/dev/null 2>&1; then
            request_count=$((request_count + 1))
        else
            log_warn "Cancellation request failed for run $run_id"
            failed=1
        fi
        sleep 1  # Rate limiting
    done

    if [[ ${#skipped_ids[@]} -gt 0 ]]; then
        log_info "Skipping ${#skipped_ids[@]} stale queued runs without jobs (not cancellable): ${skipped_ids[*]}"
    fi

    if [[ "$request_count" -gt 0 ]]; then
        log_info "Cancellation requested for $request_count stale queued runs; terminal status not verified"
    fi

    return "$failed"
}

# Require exactly one top-level JSON array (reject empty, {}, null, scalars, trailing junk).
# stdin → stdout compact array, or non-zero status.
require_json_array() {
    jq -c -e -R -s 'fromjson | if type == "array" then . else error("expected JSON array") end'
}

# Shared jq branch name validator definition (non-empty string without embedded tabs, newlines, or carriage returns).
JQ_IS_VALID_BRANCH='def is_valid_branch: type == "string" and length > 0 and (test("[\t\r\n]") | not);'

# Cancel superseded runs (older queued runs for the same workflow/branch/event)
cancel_superseded_runs() {
    local gh="${GH_CMD:-gh}"

    log_info "Checking for superseded queued runs..."

    # Group by workflow + branch + event so distinct queued workflows on the same
    # branch are not cancelled accidentally.
    local list_json
    if ! list_json=$($gh run list --repo "$REPO" --status queued --limit 50 \
        --json databaseId,workflowName,headBranch,event,createdAt 2>/dev/null); then
        log_error "Failed to list queued runs for superseded-run check"
        return 1
    fi
    if ! list_json=$(printf '%s' "$list_json" | require_json_array); then
        log_error "Queued run list was not a JSON array"
        return 1
    fi

    local superseded
    if ! superseded=$(printf '%s' "$list_json" | jq -r '
            map(. + {group_key: ((.workflowName // "") + "|" + (.headBranch // "") + "|" + (.event // ""))})
            | sort_by([.group_key, .createdAt])
            | group_by(.group_key)
            | .[]
            | select(length > 1)
            | sort_by(.createdAt)
            | .[:-1]
            | .[].databaseId
        '); then
        log_error "Failed to parse queued runs for superseded-run check"
        return 1
    fi

    if [[ -z "$superseded" ]]; then
        log_info "No superseded runs found"
        return 0
    fi

    local accepted=0
    local failed=0
    local skipped_ids=()
    local run_id
    for run_id in $superseded; do
        if ! run_has_jobs "$run_id"; then
            skipped_ids+=("$run_id")
            continue
        fi

        log_info "Requesting cancel for superseded run $run_id..."
        if $gh run cancel "$run_id" --repo "$REPO" >/dev/null 2>&1; then
            accepted=$((accepted + 1))
        else
            log_error "Cancel request refused for superseded run $run_id"
            failed=1
        fi
        sleep 1
    done

    if [[ ${#skipped_ids[@]} -gt 0 ]]; then
        log_info "Skipping ${#skipped_ids[@]} superseded queued runs without jobs (not cancellable): ${skipped_ids[*]}"
    fi

    if [[ "$failed" -ne 0 ]]; then
        return 1
    fi
    if [[ "$accepted" -gt 0 ]]; then
        log_ok "Cancel request accepted for $accepted superseded runs"
    fi
    return 0
}

# Cancel queued push runs when PR runs are waiting (PRs get priority)
prioritize_pr_runs() {
    local gh="${GH_CMD:-gh}"

    log_info "Checking if PR runs should be prioritized..."

    # Count queued PR runs vs push runs
    local pr_json push_json
    if ! pr_json=$($gh run list --repo "$REPO" --status queued --event pull_request --limit 50 --json databaseId 2>/dev/null); then
        log_error "Failed to list queued pull_request runs"
        return 1
    fi
    if ! pr_json=$(printf '%s' "$pr_json" | require_json_array); then
        log_error "Queued pull_request run list was not a JSON array"
        return 1
    fi
    if ! push_json=$($gh run list --repo "$REPO" --status queued --event push --limit 50 --json databaseId 2>/dev/null); then
        log_error "Failed to list queued push runs"
        return 1
    fi
    if ! push_json=$(printf '%s' "$push_json" | require_json_array); then
        log_error "Queued push run list was not a JSON array"
        return 1
    fi

    local pr_runs push_runs
    if ! pr_runs=$(printf '%s' "$pr_json" | jq 'length'); then
        log_error "Failed to parse queued pull_request run list"
        return 1
    fi
    if ! push_runs=$(printf '%s' "$push_json" | jq 'length'); then
        log_error "Failed to parse queued push run list"
        return 1
    fi

    if [[ "$pr_runs" -gt 5 && "$push_runs" -gt 0 ]]; then
        log_info "Many PR runs waiting ($pr_runs), cancelling queued push runs..."

        # Query candidate push runs with both databaseId and headBranch
        local push_cancel_json
        if ! push_cancel_json=$($gh run list --repo "$REPO" --status queued --event push --limit 10 --json databaseId,headBranch 2>/dev/null); then
            log_error "Failed to list push runs for PR-priority cancel"
            return 1
        fi
        if ! push_cancel_json=$(printf '%s' "$push_cancel_json" | require_json_array); then
            log_error "PR-priority push run list was not a JSON array"
            return 1
        fi

        # Validate candidate run items (must have valid positive databaseId and valid branch name)
        if ! printf '%s' "$push_cancel_json" | jq -e "${JQ_IS_VALID_BRANCH}"'
            if all(.[];
                type == "object"
                and (.databaseId | type) == "number"
                and .databaseId > 0
                and .databaseId == (.databaseId | floor)
                and (.headBranch | is_valid_branch)
            ) then . else error("invalid candidate push run shape") end' >/dev/null 2>&1; then
            log_error "Candidate push runs contain invalid or missing id/headBranch"
            return 1
        fi

        local candidate_count
        candidate_count=$(printf '%s' "$push_cancel_json" | jq 'length')
        if [[ "$candidate_count" -eq 0 ]]; then
            log_info "No queued push runs to evaluate for PR priority"
            return 0
        fi

        # Query configured repository default branch dynamically (never hardcode main)
        local default_branch_json default_branch
        if ! default_branch_json=$($gh repo view "$REPO" --json defaultBranchRef 2>/dev/null); then
            log_error "Failed to query repository default branch"
            return 1
        fi
        if ! default_branch=$(printf '%s' "$default_branch_json" | jq -e -r -R -s "${JQ_IS_VALID_BRANCH}"'
            fromjson |
            if type == "object"
                and (.defaultBranchRef | type) == "object"
                and (.defaultBranchRef.name | is_valid_branch)
            then
                .defaultBranchRef.name
            else
                error("invalid defaultBranchRef structure")
            end' 2>/dev/null); then
            log_error "Default branch query returned invalid or malformed data"
            return 1
        fi

        # Preflight selection: evaluate all candidate runs before issuing any cancellation request
        local to_cancel=()
        local candidate_rows run_id branch
        candidate_rows=$(printf '%s' "$push_cancel_json" | jq -r '.[] | "\(.databaseId)\t\(.headBranch)"')
        while IFS=$'\t' read -r run_id branch; do
            [[ -z "$run_id" ]] && continue

            # Default branch runs represent landed code / post-merge CI; never cancel them.
            if [[ "$branch" == "$default_branch" ]]; then
                log_info "Keeping push run $run_id ($branch: default branch post-merge CI)"
                continue
            fi

            # Check if the candidate branch has an open pull request.
            # On Assay, push runs for open PR branches generate required checks.
            local pr_list_raw pr_list_json open_pr_count
            if ! pr_list_raw=$($gh pr list --repo "$REPO" --head "$branch" --state open --json number 2>/dev/null); then
                log_error "Failed to query open PRs for branch $branch"
                return 1
            fi
            if ! pr_list_json=$(printf '%s' "$pr_list_raw" | require_json_array); then
                log_error "Open PR list for branch $branch was not a JSON array"
                return 1
            fi
            if ! open_pr_count=$(printf '%s' "$pr_list_json" | jq -e '
                if all(.[]; type == "object" and (.number | type) == "number" and .number > 0 and .number == (.number | floor)) then
                    length
                else
                    error("invalid pr item")
                end' 2>/dev/null); then
                log_error "Open PR query for branch $branch contained invalid or malformed entries"
                return 1
            fi
            if [[ "$open_pr_count" -gt 0 ]]; then
                log_info "Keeping push run $run_id ($branch has an open PR; this run is its required check)"
                continue
            fi

            to_cancel+=("$run_id")
        done <<< "$candidate_rows"

        if [[ ${#to_cancel[@]} -eq 0 ]]; then
            log_info "All candidate push runs protected (default branch or open PR); no cancellation requested"
            return 0
        fi

        local accepted=0 failed=0 run_id
        for run_id in "${to_cancel[@]}"; do
            [[ -z "$run_id" ]] && continue
            log_info "Requesting cancel for push run $run_id (PR priority)..."
            if $gh run cancel "$run_id" --repo "$REPO" >/dev/null 2>&1; then
                accepted=$((accepted + 1))
            else
                log_error "Cancel request refused for push run $run_id"
                failed=1
            fi
            sleep 1
        done

        if [[ "$failed" -ne 0 ]]; then
            return 1
        fi
        if [[ "$accepted" -gt 0 ]]; then
            log_ok "Cancel request accepted for $accepted push runs (PR priority)"
        fi
    else
        log_info "Queue balanced (PR: $pr_runs, push: $push_runs)"
    fi

    return 0
}

# Get queue statistics
get_queue_stats() {
    local gh="${GH_CMD:-gh}"

    local queued in_progress
    queued=$($gh api "repos/$REPO/actions/runs?status=queued" --jq '.workflow_runs | length' 2>/dev/null || echo "0")
    in_progress=$($gh api "repos/$REPO/actions/runs?status=in_progress" --jq '.workflow_runs | length' 2>/dev/null || echo "0")

    echo "queued=$queued in_progress=$in_progress"
}

# Get runner status from GitHub API
get_runner_status() {
    local status
    local gh="${GH_CMD:-gh}"
    status=$($gh api "repos/$REPO/actions/runners" --jq ".runners[] | select(.name == \"$RUNNER_NAME\") | .status" 2>/dev/null || echo "unknown")
    echo "$status"
}

runner_service_name() {
    echo "actions.runner.${REPO/\//-}.$RUNNER_NAME.service"
}

# Check if runner service is running in VM
check_runner_service() {
    local service_status
    # Use timeout to prevent hanging
    service_status=$(timeout 10 multipass exec "$VM_NAME" -- \
        sudo systemctl is-active "$(runner_service_name)" 2>/dev/null || echo "inactive")

    if [[ "$service_status" == "active" ]]; then
        return 0
    fi
    return 1
}

runner_log_has_fatal_session_error() {
    local service_name
    service_name=$(runner_service_name)

    if multipass exec "$VM_NAME" -- \
        sudo journalctl -u "$service_name" -n 200 --no-pager 2>/dev/null | \
        grep -Eiq "$RUNNER_FATAL_PATTERNS"; then
        return 0
    fi

    return 1
}

# Sync VM time via NTP (fixes token expiration due to clock drift)
sync_vm_time() {
    log_info "Synchronizing VM time via NTP..."
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- \
        sudo timedatectl set-ntp true 2>/dev/null || return $?
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- \
        sudo systemctl restart systemd-timesyncd 2>/dev/null || return $?
    sleep 3

    local vm_time host_time
    vm_time=$(timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" \
        multipass exec "$VM_NAME" -- date '+%s' 2>/dev/null) || return $?
    host_time=$(date '+%s')
    local drift=$((host_time - vm_time))

    if [[ ${drift#-} -gt 60 ]]; then
        log_warn "Clock drift detected: ${drift}s - forcing time sync"
        timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- \
            sudo date -s "@$host_time" 2>/dev/null || return $?
    fi

    log_ok "VM time synchronized (drift: ${drift}s)"
}

# Generate new runner registration token
generate_runner_token() {
    local token
    local gh="${GH_CMD:-gh}"
    token=$($gh api -X POST "repos/$REPO/actions/runners/registration-token" --jq '.token' 2>/dev/null)

    if [[ -z "$token" ]]; then
        log_error "Failed to generate runner token"
        return 1
    fi
    echo "$token"
}

# Clean up old runner configuration
cleanup_runner_config() {
    log_info "Cleaning up old runner configuration..."

    # Stop and uninstall service (MUST run from runner directory)
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- bash -c "
        set -e
        cd $RUNNER_DIR || exit 0
        if [[ -f .service ]]; then
            sudo ./svc.sh stop
            sudo ./svc.sh uninstall
        fi
    " 2>/dev/null || return $?

    # Remove old service files
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- sudo bash -c "
        set -e
        rm -f /etc/systemd/system/actions.runner.*.service
        systemctl daemon-reload
    " 2>/dev/null || return $?

    # Remove credentials to force fresh registration
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- sudo rm -f \
        "$RUNNER_DIR/.runner" \
        "$RUNNER_DIR/.credentials" \
        "$RUNNER_DIR/.credentials_rsaparams" \
        "$RUNNER_DIR/.service" \
        "$RUNNER_DIR/.runner_migrated" \
        2>/dev/null || return $?

    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- sudo chown -R \
        "$RUNNER_USER:$RUNNER_USER" \
        "$RUNNER_DIR" \
        2>/dev/null || return $?

    log_ok "Runner configuration cleaned"
}

# Configure runner with new token
configure_runner() {
    local token="$1"

    log_info "Configuring runner with new token..."

    local result
    local status
    result=$(printf '%s\n' "$token" | timeout "$RUNNER_CONFIG_TIMEOUT_SECONDS" \
        multipass exec "$VM_NAME" -- bash -lc "
        set -euo pipefail
        IFS= read -r token
        cd '$RUNNER_DIR'
        sudo chown -R '$RUNNER_USER:$RUNNER_USER' '$RUNNER_DIR'
        sudo -u '$RUNNER_USER' ./config.sh \
            --url 'https://github.com/$REPO' \
            --token \"\$token\" \
            --labels '$RUNNER_LABELS' \
            --name '$RUNNER_NAME' \
            --unattended \
            --replace
    " 2>&1) || {
        status=$?
        log_error "Runner configuration command failed with exit ${status}"
        return "$status"
    }

    # Check for success indicators (handles both fresh install and replacement)
    if echo "$result" | grep -qE "(Successfully|Settings Saved)"; then
        log_ok "Runner configured successfully"
        return 0
    else
        log_error "Runner configuration failed: success indicator missing"
        return 1
    fi
}

# Install and start runner service
start_runner_service() {
    log_info "Installing and starting runner service..."

    # MUST run svc.sh from the runner directory
    local install_result
    local status
    install_result=$(timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- bash -c "
        cd $RUNNER_DIR && sudo ./svc.sh install $RUNNER_USER 2>&1
    ") || {
        status=$?
        log_error "Runner service install failed with exit ${status}: $install_result"
        return "$status"
    }
    log_info "Install output: $install_result"

    local start_result
    start_result=$(timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" multipass exec "$VM_NAME" -- bash -c "
        cd $RUNNER_DIR && sudo ./svc.sh start 2>&1
    ") || {
        status=$?
        log_error "Runner service start failed with exit ${status}: $start_result"
        return "$status"
    }
    log_info "Start output: $start_result"

    sleep 5

    if check_runner_service; then
        log_ok "Runner service started"
        return 0
    else
        log_error "Runner service failed to start"
        return 1
    fi
}

# ==============================================================================
# Actions Cache Management (prevents "Can't find action.yml" errors)
# ==============================================================================

ACTIONS_CACHE_DIR="${ACTIONS_CACHE_DIR:-/opt/actions-runner/_work/_actions}"
ACTIONS_CACHE_MAX_AGE_DAYS="${ACTIONS_CACHE_MAX_AGE_DAYS:-7}"

# Clean old/stale actions cache entries
clean_actions_cache() {
    log_info "Cleaning actions cache (entries older than ${ACTIONS_CACHE_MAX_AGE_DAYS} days)..."

    local cleaned_count
    if ! cleaned_count=$(
        multipass exec "$VM_NAME" -- bash -lc \
            "sudo find '$ACTIONS_CACHE_DIR' -type d -mtime +${ACTIONS_CACHE_MAX_AGE_DAYS} -mindepth 2 -maxdepth 2 -print 2>/dev/null || true" \
            | wc -l \
            | tr -d '[:space:]'
    ); then
        cleaned_count=0
    fi

    if [[ "$cleaned_count" -gt 0 ]]; then
        multipass exec "$VM_NAME" -- sudo find "$ACTIONS_CACHE_DIR" -type d -mtime +"${ACTIONS_CACHE_MAX_AGE_DAYS}" -mindepth 2 -maxdepth 2 -exec rm -rf {} \; 2>/dev/null || true
        log_ok "Cleaned $cleaned_count stale cache entries"
    else
        log_info "No stale cache entries found"
    fi
}

# Force clear entire actions cache (use when corruption detected)
force_clear_actions_cache() {
    log_warn "Force clearing entire actions cache..."

    multipass exec "$VM_NAME" -- sudo rm -rf "$ACTIONS_CACHE_DIR"/* 2>/dev/null || true
    multipass exec "$VM_NAME" -- sudo mkdir -p "$ACTIONS_CACHE_DIR" 2>/dev/null || true
    multipass exec "$VM_NAME" -- sudo chown -R "$RUNNER_USER:$RUNNER_USER" "$ACTIONS_CACHE_DIR" 2>/dev/null || true

    log_ok "Actions cache cleared"
}

# Check for failed jobs with "Can't find action.yml" error
check_action_cache_failures() {
    local gh="${GH_CMD:-gh}"

    # Get recent failed runs (last 2 hours)
    local failed_runs
    failed_runs=$($gh api "repos/$REPO/actions/runs?status=failure&per_page=10" \
        --jq '.workflow_runs[] | select(.conclusion == "failure") | .id' 2>/dev/null || echo "")

    if [[ -z "$failed_runs" ]]; then
        return 1  # No failed runs
    fi

    # Check if any failed due to action cache issue
    for run_id in $failed_runs; do
        local jobs_url
        jobs_url=$($gh api "repos/$REPO/actions/runs/$run_id" --jq '.jobs_url' 2>/dev/null || echo "")

        if [[ -n "$jobs_url" ]]; then
            # Check job conclusions and look for the specific error pattern
            local job_logs
            job_logs=$($gh run view "$run_id" --repo "$REPO" --log-failed 2>/dev/null | head -50 || echo "")

            if echo "$job_logs" | grep -q "Can't find 'action.yml'"; then
                log_warn "Found action cache failure in run $run_id"
                return 0  # Found cache failure
            fi
        fi
    done

    return 1  # No cache failures found
}

# Rerun failed jobs that were caused by cache issues
rerun_cache_failed_jobs() {
    local gh="${GH_CMD:-gh}"

    log_info "Checking for jobs to rerun after cache clear..."

    local failed_runs
    failed_runs=$($gh api "repos/$REPO/actions/runs?status=failure&per_page=20" \
        --jq '.workflow_runs[] | select(.conclusion == "failure") | .id' 2>/dev/null || echo "")

    local rerun_count=0
    for run_id in $failed_runs; do
        local job_logs
        job_logs=$($gh run view "$run_id" --repo "$REPO" --log-failed 2>/dev/null | head -50 || echo "")

        if echo "$job_logs" | grep -q "Can't find 'action.yml'"; then
            log_info "Rerunning failed run $run_id..."
            $gh run rerun "$run_id" --repo "$REPO" --failed 2>/dev/null || true
            ((rerun_count++))
            sleep 2  # Avoid rate limiting
        fi
    done

    if [[ "$rerun_count" -gt 0 ]]; then
        log_ok "Triggered rerun for $rerun_count failed jobs"
    fi
}

# Auto-heal action cache issues
heal_action_cache() {
    log_info "Checking for action cache issues..."

    if check_action_cache_failures; then
        log_warn "Action cache corruption detected - initiating auto-heal"

        # Step 1: Clear the cache
        force_clear_actions_cache

        # Step 2: Rerun failed jobs
        rerun_cache_failed_jobs

        return 0
    fi

    log_info "No action cache issues detected"
    return 0
}

# ==============================================================================
# Runner Recovery
# ==============================================================================

# An idle snapshot admits recovery; it is not an atomic drain of job assignment.
# Missing registration is bootstrap, not evidence that a runner is idle.
require_recovery_admission() {
    local gh="${GH_CMD:-gh}" payload admission
    local LC_ALL=C
    if ! payload=$(set -o pipefail; timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" \
        "$gh" api --paginate "repos/$REPO/actions/runners?per_page=100" 2>/dev/null \
        | head -c 1048577); then
        log_error "Recovery refused: runner observation unavailable"
        return 1
    fi
    if [[ ${#payload} -gt 1048576 ]]; then
        log_error "Recovery refused: runner observation exceeds limit"
        return 1
    fi
    # Validate every page before selecting; duplicate names must not select row one.
    # shellcheck disable=SC2016
    if ! admission=$(printf '%s' "$payload" | jq -sr --arg name "$RUNNER_NAME" '
        if length == 0 or any(.[];
            type != "object" or (.runners | type) != "array") then
            "unknown"
        elif any(.[].runners[]; type != "object" or (.name | type) != "string") then
            "unknown"
        else
            [.[].runners[] | select(.name == $name)] |
            if length == 0 then "not_found"
            elif length != 1 then "ambiguous"
            else .[0] |
                if (.id | type) != "number" then "unknown"
                elif .id <= 0 or .id != (.id | floor) then "unknown"
                elif (.busy | type) != "boolean" then "unknown"
                elif .status != "online" and .status != "offline" then "unknown"
                elif .busy then "busy"
                else "idle"
                end
            end
        end' 2>/dev/null); then
        admission=unknown
    fi
    if [[ "$admission" != idle ]]; then
        log_error "Recovery refused: runner observation $admission"
        return 1
    fi
}

# The API snapshot can read `offline` while the guest is executing a job (#2985:
# three teardowns, each a `svc.sh stop` under a running Runner.Worker). The
# guest process table is the second signal the stop decision requires. pgrep
# exit 1 is the only reading that means idle; a match, an error, or a timed-out
# probe all refuse, because stopping a runner of unknown liveness is the fault.
require_guest_quiescence() {
    local rc=0
    timeout "$MULTIPASS_RECOVERY_TIMEOUT_SECONDS" \
        multipass exec "$VM_NAME" -- pgrep -x Runner.Worker >/dev/null 2>&1 || rc=$?
    case "$rc" in
        1) return 0 ;;
        0) log_error "Recovery refused: a Runner.Worker process is executing in the guest" ;;
        124) log_error "Recovery refused: guest worker probe timed out" ;;
        *) log_error "Recovery refused: guest worker probe failed (exit $rc)" ;;
    esac
    return 1
}

# Full recovery procedure
recover_runner() {
    require_recovery_admission || return $?
    require_guest_quiescence || return $?
    log_warn "Starting runner recovery..."

    # Step 1: Sync time
    sync_vm_time || return $?

    # Step 2: Clean up old config before generating the short-lived token. A
    # stalled VM command must not leave a token aging while cleanup is blocked.
    cleanup_runner_config || return $?

    # Step 3: Generate the token immediately before its only use.
    local token
    token=$(generate_runner_token) || return 1

    # Step 4: Configure with the fresh token.
    configure_runner "$token" || return $?

    # Step 5: Start service
    start_runner_service || return $?

    # Step 6: Verify online status
    sleep 10
    local status
    status=$(get_runner_status)

    if [[ "$status" == "online" ]]; then
        log_ok "Runner recovery successful! Status: online"
        return 0
    else
        log_error "Runner recovery completed but status is: $status"
        return 1
    fi
}

# Main health check logic
health_check() {
    log_info "=== Runner Health Check Started ==="

    # Pre-flight checks
    check_gh_auth || return 1
    check_vm_running || return 1
    ensure_assay_cli_current || return 1

    # Get current status
    local status
    status=$(get_runner_status)
    log_info "Runner '$RUNNER_NAME' status: $status"

    if [[ "$status" == "online" ]]; then
        # Runner is online - perform maintenance tasks

        # 1. Fail the tick on a failed request; do not report healthy or continue
        # maintenance. Propagate explicitly even when a caller suppresses errexit.
        cancel_stale_jobs || return $?

        # 2. Cancel superseded runs (duplicates for same branch)
        cancel_superseded_runs || return $?

        # PR-priority cancellation is explicit-only: a health tick must not
        # discard push evidence merely because PR runs are waiting.

        # 3. Check for action cache issues
        heal_action_cache

        # 4. Periodic cache cleanup
        clean_actions_cache

        log_ok "Runner is healthy"
        return 0
    fi

    # Runner is not online - recover immediately for known fatal
    # registration/session failures, even if the queue is currently empty.
    if runner_log_has_fatal_session_error; then
        log_warn "Runner logs show fatal registration/session failure - attempting recovery"
        recover_runner
        return $?
    fi

    # Runner is not online - check if there are queued jobs
    if check_queued_jobs; then
        log_warn "Runner offline with queued jobs - attempting recovery"
        recover_runner
        return $?
    fi

    # No queued jobs, but still check service health
    if ! check_runner_service; then
        log_warn "Runner service not running - attempting recovery"
        recover_runner
        return $?
    fi

    log_warn "Runner offline but no queued jobs and no fatal service signal detected - skipping recovery"
    return 0
}

# Match only entries owned by this installer: marked entries, or the exact
# pre-marker command position emitted by older versions.
cron_line_is_managed() {
    local line="$1"
    local marker="$2"
    local schedule_prefix="$3"
    local escaped_script_path="$4"
    local escaped_lock_file="$5"

    if [[ "$line" == *" ${marker}" ]]; then
        return 0
    fi

    [[ "$line" == "$schedule_prefix"* ]] || return 1
    local command="${line#"$schedule_prefix"}"

    # The deployed pre-marker installer included this PATH before GH_TOKEN_FILE.
    if [[ "$command" =~ ^PATH=([^[:space:]\\]|\\.)+[[:space:]]+ ]]; then
        command="${command:${#BASH_REMATCH[0]}}"
    fi

    # Older installers optionally emitted GH_TOKEN_FILE before the script.
    # Match that shell-escaped assignment structurally, not against today's
    # configured value, so configuration changes cannot retain a second job.
    if [[ "$command" =~ ^GH_TOKEN_FILE=([^[:space:]\\]|\\.)+[[:space:]]+ ]]; then
        command="${command:${#BASH_REMATCH[0]}}"
    fi

    local lock_prefix="/usr/bin/lockf -t 0 ${escaped_lock_file} "
    if [[ "$command" == "$lock_prefix"* ]]; then
        command="${command#"$lock_prefix"}"
    fi

    [[ "$command" == "$escaped_script_path" || \
        "$command" == "$escaped_script_path "* ]]
}

# Install cron job
install_cron() {
    local script_path
    script_path=$(realpath "${BASH_SOURCE[0]}")
    local env_prefix="PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin "
    local escaped_script_path
    local escaped_log_file
    printf -v escaped_script_path '%q' "$script_path"
    printf -v escaped_log_file '%q' "$LOG_FILE"
    if [[ -n "$GH_TOKEN_FILE" ]]; then
        local escaped_gh_token_file
        printf -v escaped_gh_token_file '%q' "$GH_TOKEN_FILE"
        env_prefix+="GH_TOKEN_FILE=${escaped_gh_token_file} "
    fi
    local escaped_lock_file
    printf -v escaped_lock_file '%q' "$HEALTH_CHECK_LOCK_FILE"
    local cron_marker="# assay-bpf-runner-health-check"
    local schedule_prefix="*/5 * * * * "
    local cron_entry="*/5 * * * * ${env_prefix}/usr/bin/lockf -t 0 ${escaped_lock_file} ${escaped_script_path} >> ${escaped_log_file} 2>&1 ${cron_marker}"

    local existing_crontab
    local crontab_output
    local crontab_status=0
    crontab_output=$(LC_ALL=C crontab -l 2>&1) || crontab_status=$?
    if [[ "$crontab_status" -eq 0 ]]; then
        existing_crontab="$crontab_output"
    elif [[ "$crontab_status" -eq 1 && \
        "$crontab_output" =~ ^(crontab:[[:space:]])?no[[:space:]]crontab[[:space:]]for[[:space:]][^[:space:]]+$ ]]; then
        existing_crontab=""
    else
        return "$crontab_status"
    fi
    local managed_count=0
    local canonical_count=0
    while IFS= read -r line; do
        if cron_line_is_managed "$line" "$cron_marker" "$schedule_prefix" "$escaped_script_path" "$escaped_lock_file"; then
            managed_count=$((managed_count + 1))
            if [[ "$line" == "$cron_entry" ]]; then
                canonical_count=$((canonical_count + 1))
            fi
        fi
    done <<<"$existing_crontab"

    if [[ "$managed_count" -eq 1 && "$canonical_count" -eq 1 ]]; then
        echo "Cron job already installed"
        echo "$cron_entry"
    else
        local replacement
        replacement=$({
            while IFS= read -r line; do
                if ! cron_line_is_managed "$line" "$cron_marker" "$schedule_prefix" "$escaped_script_path" "$escaped_lock_file"; then
                    printf '%s\n' "$line"
                fi
            done <<<"$existing_crontab"
            echo "$cron_entry"
        })
        printf '%s\n' "$replacement" | crontab - || return $?
        echo "Cron job installed or updated: $cron_entry"
        if [[ -z "$GH_TOKEN_FILE" ]]; then
            echo "⚠️  No GH_TOKEN_FILE set; cron runs rely on interactive gh auth state."
        fi
    fi
}

# Show status
show_status() {
    # Initialize gh path for status display
    check_gh_auth 2>/dev/null || true
    local gh="${GH_CMD:-gh}"

    echo "=== Runner Status ==="
    echo "VM: $VM_NAME"

    if check_vm_running 2>/dev/null; then
        echo "VM State: Running"
    else
        echo "VM State: Not Running"
    fi

    local status
    status=$(get_runner_status 2>/dev/null || echo "unknown")
    echo "GitHub Status: $status"

    if check_runner_service 2>/dev/null; then
        echo "Service: active"
    else
        echo "Service: inactive"
    fi

    if runner_log_has_fatal_session_error 2>/dev/null; then
        echo "Runner Log Health: fatal registration/session error detected"
    else
        echo "Runner Log Health: no fatal registration/session error detected"
    fi

    echo ""
    echo "=== Assay CLI ==="
    local latest_tag current_version
    latest_tag=$(latest_assay_tag 2>/dev/null || true)
    current_version=$(runner_user_assay_version)
    echo "Latest Release: ${latest_tag:-unknown}"
    echo "Runner PATH Version: ${current_version:-missing}"
    if [[ -n "$latest_tag" && "$current_version" == "${latest_tag#v}" ]]; then
        echo "Assay CLI Health: current"
    else
        echo "Assay CLI Health: stale or unknown (run /usr/local/sbin/update-assay-latest on the VM)"
    fi

    echo ""
    echo "=== Job Queue ==="
    local queued in_progress
    queued=$($gh api "repos/$REPO/actions/runs?status=queued" --jq '.workflow_runs | length' 2>/dev/null || echo "?")
    in_progress=$($gh api "repos/$REPO/actions/runs?status=in_progress" --jq '.workflow_runs | length' 2>/dev/null || echo "?")
    echo "Queued: $queued"
    echo "In Progress: $in_progress"

    # Check for stale jobs
    local cutoff_time stale_count
    cutoff_time=$(date -u -v-"${STALE_JOB_HOURS}"H '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || \
                  date -u -d "${STALE_JOB_HOURS} hours ago" '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || echo "")
    if [[ -n "$cutoff_time" ]]; then
        stale_count=$($gh run list --repo "$REPO" --status queued --limit 50 --json createdAt 2>/dev/null | \
            jq -r --arg cutoff "$cutoff_time" '[.[] | select(.createdAt < $cutoff)] | length' || echo "?")
        echo "Stale (>${STALE_JOB_HOURS}h): $stale_count"
        if [[ "$stale_count" != "?" && "$stale_count" -gt 0 ]]; then
            echo "⚠️  Run --cancel-stale to clean up"
        fi
    fi

    local failed
    failed=$($gh api "repos/$REPO/actions/runs?status=failure&per_page=10" --jq '.workflow_runs | length' 2>/dev/null || echo "?")
    echo "Recent Failed: $failed"

    echo ""
    echo "=== Actions Cache ==="
    local cache_size cache_entries
    cache_size=$(timeout 10 multipass exec "$VM_NAME" -- du -sh "$ACTIONS_CACHE_DIR" 2>/dev/null | cut -f1 || echo "?")
    if ! cache_entries=$(
        timeout 10 multipass exec "$VM_NAME" -- bash -lc \
            "find '$ACTIONS_CACHE_DIR' -maxdepth 2 -type d -print 2>/dev/null || true" \
            | wc -l \
            | tr -d '[:space:]'
    ); then
        cache_entries="?"
    fi
    echo "Cache Size: $cache_size"
    echo "Cache Entries: $cache_entries"

    # Check for potential cache issues
    if check_action_cache_failures 2>/dev/null; then
        echo "Cache Health: ⚠️  FAILURES DETECTED (run --heal-cache)"
    else
        echo "Cache Health: ✅ OK"
    fi

    echo ""
    echo "Recent log entries:"
    tail -10 "$LOG_FILE" 2>/dev/null || echo "(no log file)"
}

# Main
main() {
case "${1:-}" in
    --install-cron)
        install_cron
        ;;
    --status)
        show_status
        ;;
    --recover)
        rotate_log
        check_gh_auth || exit 1
        check_vm_running || exit 1
        recover_runner
        ;;
    --clean-cache)
        rotate_log
        check_vm_running || exit 1
        clean_actions_cache
        ;;
    --clear-cache)
        rotate_log
        check_vm_running || exit 1
        force_clear_actions_cache
        ;;
    --heal-cache)
        rotate_log
        check_gh_auth || exit 1
        check_vm_running || exit 1
        heal_action_cache
        ;;
    --cancel-stale)
        rotate_log
        check_gh_auth || exit 1
        cancel_stale_jobs
        ;;
    --cancel-superseded)
        rotate_log
        check_gh_auth || exit 1
        cancel_superseded_runs || exit $?
        ;;
    --prioritize-prs)
        rotate_log
        check_gh_auth || exit 1
        prioritize_pr_runs || exit $?
        ;;
    --optimize-queue)
        rotate_log
        check_gh_auth || exit 1
        cancel_stale_jobs
        cancel_superseded_runs || exit $?
        prioritize_pr_runs || exit $?
        ;;
    --help|-h)
        echo "Usage: $0 [OPTIONS]"
        echo ""
        echo "Options:"
        echo "  (none)          Run health check and maintenance (excluding PR-priority cancellation)"
        echo "  --install-cron  Install cron job (every 5 minutes)"
        echo "  --status        Show current status"
        echo "  --recover       Force full runner recovery"
        echo ""
        echo "Cache Management:"
        echo "  --clean-cache   Remove stale cache entries (older than ${ACTIONS_CACHE_MAX_AGE_DAYS} days)"
        echo "  --clear-cache   Force clear entire actions cache"
        echo "  --heal-cache    Detect cache failures, clear cache, rerun failed jobs"
        echo ""
        echo "Queue Management:"
        echo "  --cancel-stale      Cancel queued jobs older than ${STALE_JOB_HOURS} hours"
        echo "  --cancel-superseded Cancel older duplicate runs for same branch"
        echo "  --prioritize-prs    Explicitly cancel push runs when many PR runs wait (protects default and open-PR branches)"
        echo "  --optimize-queue    Run all queue optimizations (stale + superseded + PR priority)"
        echo ""
        echo "Environment Variables:"
        echo "  STALE_JOB_HOURS           Hours before queued job is considered stale (default: 4)"
        echo "  ACTIONS_CACHE_MAX_AGE_DAYS Days before cache entry is stale (default: 7)"
        echo "  GH_TOKEN_FILE             Optional file containing a GitHub token for non-interactive cron auth"
        echo ""
        echo "  --help          Show this help"
        ;;
    *)
        rotate_log
        health_check
        ;;
esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    case "${1:-}" in
        --help|-h) main "$@" ;;
        *) exec python3 "$(dirname "${BASH_SOURCE[0]}")/maintenance.py" controller health "$@" ;;
    esac
fi
