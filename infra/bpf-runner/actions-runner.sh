#!/bin/bash
# Shared download contract for setup.sh and register_local.sh (embedded in its guest script).
# Official actions/runner v2.338.2 release asset digests, published 2026-10-26.
ACTIONS_RUNNER_VERSION="2.338.2"
ACTIONS_RUNNER_SHA256_LINUX_ARM64="670adb2f268fe21dcbb58b3db0e0aa9d5b3bddfe2c651481336e561ff86de945"
ACTIONS_RUNNER_SHA256_LINUX_X64="baebf204307bac6193480852732f0aba2ae97b6c5597c244f4d5558390147c40"

install_actions_runner() (
    # Subshell keeps the caller's directory unchanged. Do not rely on its errexit.
    local destination="$1" architecture="$2" package checksum archive url installed
    case "$architecture" in
        amd64) package=x64; checksum="$ACTIONS_RUNNER_SHA256_LINUX_X64" ;;
        arm64) package=arm64; checksum="$ACTIONS_RUNNER_SHA256_LINUX_ARM64" ;;
        *) echo "ERROR: actions-runner-unsupported-architecture: $architecture" >&2; return 1 ;;
    esac
    archive="actions-runner-linux-${package}-${ACTIONS_RUNNER_VERSION}.tar.gz"
    url="https://github.com/actions/runner/releases/download/v${ACTIONS_RUNNER_VERSION}/${archive}"
    echo "Pinned actions-runner version: ${ACTIONS_RUNNER_VERSION} ($architecture)"
    cd "$destination" || return 1
    if ! curl -fL -o "$archive" "$url"; then
        echo "ERROR: actions-runner-download-failed" >&2
        return 1
    fi
    if ! printf '%s  %s\n' "$checksum" "$archive" | sha256sum -c -; then
        echo "ERROR: actions-runner-checksum-mismatch: expected $checksum" >&2
        return 1
    fi
    tar xzf "$archive" || return 1
    rm "$archive" || return 1
    if ! installed="$(./bin/Runner.Listener --version 2>/dev/null)"; then
        echo "ERROR: actions-runner-version-check-failed" >&2
        return 1
    fi
    installed="$(printf '%s' "$installed" | tr -d '[:space:]')"
    if [ "$installed" != "$ACTIONS_RUNNER_VERSION" ]; then
        echo "ERROR: actions-runner-version-mismatch: expected $ACTIONS_RUNNER_VERSION, got ${installed:-<empty>}" >&2
        return 1
    fi
)
