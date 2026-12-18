#!/usr/bin/env bash
# Mutation anchors intentionally preserve literal shell and Actions expressions.
# shellcheck disable=SC2016
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKFLOW="${WORKFLOW:-${ROOT}/.github/workflows/published-release-golden-path.yml}"
DRIVER="${DRIVER:-${ROOT}/scripts/ci/published-release-platform-opening.sh}"
CHECKER="${ROOT}/scripts/ci/check-published-release-platform-opening-contract.py"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

[[ -f "$WORKFLOW" ]] || fail "missing published-release golden-path workflow"
[[ -f "$CHECKER" ]] || fail "missing published-release platform-opening checker"

python3 "$CHECKER" --workflow "$WORKFLOW" --driver "$DRIVER"
python3 "$CHECKER" --probe-opening-doctor --driver "$DRIVER"

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

expect_mutation_failure() {
  local name="$1" target="$2" old="$3" new="$4" expected="$5"
  local case_root="$scratch/$name"
  mkdir -p "$case_root"
  cp "$WORKFLOW" "$case_root/workflow.yml"
  if [[ -f "$DRIVER" ]]; then
    cp "$DRIVER" "$case_root/driver.sh"
  else
    : >"$case_root/driver.sh"
  fi
  python3 - "$case_root/$target" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if python3 "$CHECKER" \
      --workflow "$case_root/workflow.yml" \
      --driver "$case_root/driver.sh" \
      >"$case_root/output" 2>&1; then
    fail "mutation stayed green: $name"
  fi
  grep -F "$expected" "$case_root/output" >/dev/null \
    || fail "mutation $name missed expected guard: $expected"
}

expect_comment_only_green() {
  local case_root="$scratch/comment-only-control"
  mkdir -p "$case_root"
  cp "$WORKFLOW" "$case_root/workflow.yml"
  cp "$DRIVER" "$case_root/driver.sh"
  python3 - "$case_root/workflow.yml" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
anchor = "  published-windows-journey:\n"
if text.count(anchor) != 1:
    raise SystemExit("Windows journey anchor is not unique")
path.write_text(text.replace(anchor, anchor + "    # if: false\n", 1), encoding="utf-8")
PY
  python3 "$CHECKER" \
    --workflow "$case_root/workflow.yml" \
    --driver "$case_root/driver.sh" >/dev/null \
    || fail "comment-only control went red"
}

expect_mutation_failure \
  "windows-unzip-restored" "driver.sh" \
  '    "$POWERSHELL" -NoLogo -NoProfile -NonInteractive -Command \' \
  '    unzip -q "$downloads/$asset_name"; : -NoLogo -NoProfile -NonInteractive -Command \' \
  "opening driver must open the Windows zip with PowerShell, as the installer does, not unzip"

expect_mutation_failure \
  "windows-runner-removed" "workflow.yml" \
  $'          - os: windows-latest\n            label: Windows x86_64\n            target: x86_64-pc-windows-msvc' \
  $'          - os: ubuntu-latest\n            label: Windows x86_64\n            target: x86_64-pc-windows-msvc' \
  "opening job must run on windows-latest"

expect_mutation_failure \
  "macos-runner-removed" "workflow.yml" \
  "macos-latest" "ubuntu-latest" \
  "opening job must run on macos-latest"

expect_mutation_failure \
  "windows-target-drifted" "workflow.yml" \
  $'          - os: windows-latest\n            label: Windows x86_64\n            target: x86_64-pc-windows-msvc' \
  $'          - os: windows-latest\n            label: Windows x86_64\n            target: x86_64-unknown-linux-gnu' \
  "opening job must name the published Windows archive target"

expect_mutation_failure \
  "linux-arm-matrix-removed" "workflow.yml" \
  "            target: aarch64-unknown-linux-gnu" \
  "            target: x86_64-pc-windows-msvc" \
  "Linux journey matrix must include aarch64-unknown-linux-gnu"

expect_mutation_failure \
  "linux-journey-artifact-collision" "workflow.yml" \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}' \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ inputs.release_tag }}-${{ github.sha }}' \
  "Linux journey artifact names must include matrix.target"

expect_mutation_failure \
  "linux-arm-row-comment-only" "workflow.yml" \
  $'          - os: ubuntu-24.04-arm\n            label: Linux arm64\n            target: aarch64-unknown-linux-gnu' \
  $'          # - os: ubuntu-24.04-arm\n          #   label: Linux arm64\n          #   target: aarch64-unknown-linux-gnu' \
  "Linux journey matrix must include aarch64-unknown-linux-gnu"

expect_mutation_failure \
  "linux-arm-runner-comment-only" "workflow.yml" \
  "          - os: ubuntu-24.04-arm" \
  $'          - os: ubuntu-latest\n          # ubuntu-24.04-arm' \
  "Linux arm64 journey must use ubuntu-24.04-arm"

expect_mutation_failure \
  "linux-job-runs-on-not-matrix-os" "workflow.yml" \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey\n    runs-on: ${{ matrix.os }}' \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey\n    runs-on: ubuntu-latest' \
  "Linux journey job must set runs-on: \${{ matrix.os }}"

expect_mutation_failure \
  "windows-full-driver-removed" "workflow.yml" \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          bash scripts/ci/published-release-golden-path.sh \\' \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          bash scripts/ci/published-release-platform-opening.sh \\' \
  "Linux, Darwin, and Windows journeys must each invoke the golden-path driver"


expect_mutation_failure \
  "same-run-artifact" "workflow.yml" \
  "      - name: Checkout the opening harness" \
  $'      - name: Fetch same-run build artifact\n        uses: actions/download-artifact@v4\n      - name: Checkout the opening harness' \
  "published-release workflow must not consume a same-run build artifact"

expect_mutation_failure \
  "release-url-rewritten" "driver.sh" \
  'asset_url="https://github.com/${REPO}/releases/download/${release_tag}/${asset_name}"' \
  'asset_url="file://${GITHUB_WORKSPACE}/target/release/${asset_name}"' \
  "opening driver must bind the public release-by-tag download URL exactly once"

expect_mutation_failure \
  "version-from-cargo" "driver.sh" \
  'expected_version="${release_tag#v}"' \
  'expected_version="$(python3 -c "from pathlib import Path; import sys; sys.path.insert(0,\"scripts/ci/lib\"); from workspace_version import read_workspace_version; print(read_workspace_version(Path(\"Cargo.toml\")))")"' \
  "opening driver must compare version to the release tag, not Cargo.toml"

expect_mutation_failure \
  "tree-built-binary" "driver.sh" \
  'fail "assay version mismatch: expected ${expected_version}, got ${version_out}"' \
  $'cargo build --locked -p assay-cli --bin assay\n  fail "assay version mismatch: expected ${expected_version}, got ${version_out}"' \
  "opening driver must not run a tree-built binary"

expect_comment_only_green

echo "ok: published-release platform-opening contract"
