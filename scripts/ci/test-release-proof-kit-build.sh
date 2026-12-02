#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$ROOT/scripts/ci/release_proof_kit_build.sh"
TEST_TEMP_DIR=""

compute_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  else
    shasum -a 256 "$file" | awk '{print $1}'
  fi
}

make_fake_gh() {
  local path="$1"
  cat >"$path" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

printf '%s\n' "$*" >> "$FAKE_GH_LOG"

if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  echo "gh version 2.88.1 (2026-03-12)"
  exit 0
fi

if [ "${1:-}" = "attestation" ] && [ "${2:-}" = "trusted-root" ]; then
  if [ "${FAKE_TRUSTED_ROOT_FAIL:-0}" = "1" ]; then
    echo "simulated trusted-root failure" >&2
    exit 1
  fi
  cat "$FAKE_TRUSTED_ROOT_CONTENT"
  exit 0
fi

if [ "${1:-}" = "attestation" ] && [ "${2:-}" = "download" ]; then
  mode="${FAKE_DOWNLOAD_MODE:-single}"
  case "$mode" in
    single)
      cp "$FAKE_DOWNLOAD_CONTENT" "$PWD/$FAKE_DOWNLOAD_FILENAME"
      ;;
    none)
      ;;
    multiple)
      cp "$FAKE_DOWNLOAD_CONTENT" "$PWD/$FAKE_DOWNLOAD_FILENAME"
      cp "$FAKE_DOWNLOAD_CONTENT" "$PWD/${FAKE_DOWNLOAD_FILENAME}.extra"
      ;;
    fail)
      echo "simulated download failure" >&2
      exit 1
      ;;
    *)
      echo "unknown download mode: $mode" >&2
      exit 1
      ;;
  esac
  exit 0
fi

if [ "${1:-}" = "attestation" ] && [ "${2:-}" = "verify" ]; then
  if [ "${FAKE_VERIFY_FAIL:-0}" = "1" ]; then
    echo "simulated attestation verify failure" >&2
    exit 1
  fi
  exit 0
fi

if [ "${1:-}" = "release" ] && [ "${2:-}" = "verify" ]; then
  exit 0
fi

if [ "${1:-}" = "release" ] && [ "${2:-}" = "verify-asset" ]; then
  exit 0
fi

echo "unexpected gh invocation: $*" >&2
exit 1
EOF
  chmod +x "$path"
}

write_summary() {
  local path="$1"
  local asset_name="$2"
  local asset_digest="$3"
  cat >"$path" <<EOF
{
  "schema_version": 1,
  "verification_policy": {
    "repo": "Rul1an/assay",
    "signer_workflow": "Rul1an/assay/.github/workflows/release.yml",
    "cert_oidc_issuer": "https://token.actions.githubusercontent.com",
    "source_ref": "refs/tags/v9.9.9",
    "source_digest": "abc123def456",
    "predicate_type": "https://slsa.dev/provenance/v1",
    "deny_self_hosted_runners": true
  },
  "assets": [
    {
      "name": "$asset_name",
      "sha256": "$asset_digest",
      "raw_attestation_file": "$asset_name.attestation.json",
      "verified_attestations": 1,
      "predicate_types": [
        "https://slsa.dev/provenance/v1"
      ],
      "verified_timestamp_count": 1,
      "subjects": []
    }
  ]
}
EOF
}

write_summary_sha() {
  local summary="$1"
  local out="$2"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$summary" >"$out"
  else
    shasum -a 256 "$summary" >"$out"
  fi
}

setup_success_fixture() {
  local temp_dir="$1"
  local assets_dir="$temp_dir/assets"
  local summary="$temp_dir/release-provenance.json"
  local summary_sha="$temp_dir/release-provenance.json.sha256"
  local trusted_root="$temp_dir/trusted_root.jsonl"
  local bundle="$temp_dir/downloaded-bundle.jsonl"
  local fake_gh="$temp_dir/fake-gh"
  local gh_log="$temp_dir/gh.log"
  local asset_name="assay-v9.9.9-x86_64-unknown-linux-gnu.tar.gz"
  local asset_path="$assets_dir/$asset_name"

  mkdir -p "$assets_dir"
  printf 'release-bytes\n' >"$asset_path"
  local digest
  digest="$(compute_sha256 "$asset_path")"

  write_summary "$summary" "$asset_name" "$digest"
  write_summary_sha "$summary" "$summary_sha"

  printf '{"trusted":"root"}\n' >"$trusted_root"
  printf '{"bundle":"ok"}\n' >"$bundle"
  : >"$gh_log"
  make_fake_gh "$fake_gh"

  SUCCESS_ASSETS_DIR="$assets_dir"
  SUCCESS_SUMMARY="$summary"
  SUCCESS_SUMMARY_SHA="$summary_sha"
  SUCCESS_TRUSTED_ROOT="$trusted_root"
  SUCCESS_BUNDLE="$bundle"
  SUCCESS_FAKE_GH="$fake_gh"
  SUCCESS_GH_LOG="$gh_log"
  SUCCESS_ASSET_NAME="$asset_name"
}

run_success_case() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  local out_archive="$temp_dir/release/assay-v9.9.9-release-proof-kit.tar.gz"

  FAKE_GH_LOG="$SUCCESS_GH_LOG" \
  FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
  FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
  FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
  FAKE_DOWNLOAD_MODE="single" \
  GH_BIN="$SUCCESS_FAKE_GH" \
  ASSETS_DIR="$SUCCESS_ASSETS_DIR" \
  PROVENANCE_SUMMARY="$SUCCESS_SUMMARY" \
  PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
  OUT_ARCHIVE="$out_archive" \
  VERSION="v9.9.9" \
  bash "$SCRIPT"

  test -f "$out_archive"

  local extract_dir="$temp_dir/extract"
  mkdir -p "$extract_dir"
  tar -xzf "$out_archive" -C "$extract_dir"

  local kit_root="$extract_dir/release-proof-kit"
  test -f "$kit_root/manifest.json"
  test -f "$kit_root/trusted_root.jsonl"
  test -f "$kit_root/release-provenance.json"
  test -f "$kit_root/release-provenance.json.sha256"
  test -f "$kit_root/bundles/$SUCCESS_ASSET_NAME.jsonl"
  test -f "$kit_root/verify-offline.sh"
  test -f "$kit_root/verify-release-online.sh"
  test -f "$kit_root/README.md"

  jq -e --slurpfile summary "$SUCCESS_SUMMARY" '
    .repo == $summary[0].verification_policy.repo and
    .signer_workflow == $summary[0].verification_policy.signer_workflow and
    .cert_oidc_issuer == $summary[0].verification_policy.cert_oidc_issuer and
    .source_ref == $summary[0].verification_policy.source_ref and
    .source_digest == $summary[0].verification_policy.source_digest and
    .predicate_type == $summary[0].verification_policy.predicate_type and
    .deny_self_hosted_runners == $summary[0].verification_policy.deny_self_hosted_runners
  ' "$kit_root/manifest.json" >/dev/null

  grep -F 'canonical offline verification path' "$kit_root/README.md" >/dev/null
  grep -F 'general Sigstore verification' "$kit_root/README.md" >/dev/null
  grep -F 'convenience-only' "$kit_root/verify-release-online.sh" >/dev/null

  local verify_log="$temp_dir/verify-offline.log"
  : >"$verify_log"
  FAKE_GH_LOG="$verify_log" \
  GH_BIN="$SUCCESS_FAKE_GH" \
  JQ_BIN="jq" \
  "$kit_root/verify-offline.sh" --assets-dir "$SUCCESS_ASSETS_DIR"

  grep -F 'attestation verify' "$verify_log" >/dev/null
  grep -F -- '--bundle' "$verify_log" >/dev/null
  grep -F -- '--custom-trusted-root' "$verify_log" >/dev/null
  grep -F -- '--repo Rul1an/assay' "$verify_log" >/dev/null
  grep -F -- '--signer-workflow Rul1an/assay/.github/workflows/release.yml' "$verify_log" >/dev/null
  grep -F -- '--source-ref refs/tags/v9.9.9' "$verify_log" >/dev/null
  grep -F -- '--source-digest abc123def456' "$verify_log" >/dev/null
  grep -F -- '--predicate-type https://slsa.dev/provenance/v1' "$verify_log" >/dev/null
  grep -F -- '--deny-self-hosted-runners' "$verify_log" >/dev/null
  grep -F "attestation download ${SUCCESS_ASSETS_DIR}/${SUCCESS_ASSET_NAME}" "$SUCCESS_GH_LOG" >/dev/null
}

# Relative ASSETS_DIR must be resolved to an absolute path before per-asset scratch
# dirs run `gh attestation download` (see release_proof_kit_build.sh). A log grep
# against an already-absolute mktemp path does not catch missing normalization.
run_relative_assets_dir_normalization_case() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  local out_archive="$temp_dir/release/relative-assets-proof-kit.tar.gz"
  mkdir -p "$(dirname "$out_archive")"

  : >"$SUCCESS_GH_LOG"
  (
    cd "$temp_dir"
    FAKE_GH_LOG="$SUCCESS_GH_LOG" \
      FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
      FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
      FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
      FAKE_DOWNLOAD_MODE="single" \
      GH_BIN="$SUCCESS_FAKE_GH" \
      ASSETS_DIR="assets" \
      PROVENANCE_SUMMARY="$SUCCESS_SUMMARY" \
      PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
      OUT_ARCHIVE="$out_archive" \
      VERSION="v9.9.9" \
      bash "$SCRIPT"
  )

  test -f "$out_archive"
  local expected_asset_path
  expected_asset_path="$(cd "$temp_dir/assets" && pwd)/$SUCCESS_ASSET_NAME"
  grep -F "attestation download ${expected_asset_path}" "$SUCCESS_GH_LOG" >/dev/null
}

run_asset_set_mismatch_case() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  printf 'extra\n' >"$SUCCESS_ASSETS_DIR/extra.zip"
  local out_archive="$temp_dir/release/mismatch.tar.gz"

  if FAKE_GH_LOG="$SUCCESS_GH_LOG" \
    FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
    FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
    FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
    FAKE_DOWNLOAD_MODE="single" \
    GH_BIN="$SUCCESS_FAKE_GH" \
    ASSETS_DIR="$SUCCESS_ASSETS_DIR" \
    PROVENANCE_SUMMARY="$SUCCESS_SUMMARY" \
    PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
    OUT_ARCHIVE="$out_archive" \
    VERSION="v9.9.9" \
    bash "$SCRIPT" >/dev/null 2>&1; then
    echo "expected asset-set mismatch to fail" >&2
    exit 1
  fi

  test ! -e "$out_archive"
}

run_missing_bundle_case() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  local out_archive="$temp_dir/release/missing-bundle.tar.gz"

  if FAKE_GH_LOG="$SUCCESS_GH_LOG" \
    FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
    FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
    FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
    FAKE_DOWNLOAD_MODE="none" \
    GH_BIN="$SUCCESS_FAKE_GH" \
    ASSETS_DIR="$SUCCESS_ASSETS_DIR" \
    PROVENANCE_SUMMARY="$SUCCESS_SUMMARY" \
    PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
    OUT_ARCHIVE="$out_archive" \
    VERSION="v9.9.9" \
    bash "$SCRIPT" >/dev/null 2>&1; then
    echo "expected missing bundle case to fail" >&2
    exit 1
  fi

  test ! -e "$out_archive"
}

run_trusted_root_failure_case() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  local out_archive="$temp_dir/release/trusted-root-failure.tar.gz"

  if FAKE_GH_LOG="$SUCCESS_GH_LOG" \
    FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
    FAKE_TRUSTED_ROOT_FAIL="1" \
    FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
    FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
    FAKE_DOWNLOAD_MODE="single" \
    GH_BIN="$SUCCESS_FAKE_GH" \
    ASSETS_DIR="$SUCCESS_ASSETS_DIR" \
    PROVENANCE_SUMMARY="$SUCCESS_SUMMARY" \
    PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
    OUT_ARCHIVE="$out_archive" \
    VERSION="v9.9.9" \
    bash "$SCRIPT" >/dev/null 2>&1; then
    echo "expected trusted-root failure case to fail" >&2
    exit 1
  fi

  test ! -e "$out_archive"
}

# A kit built over two archives, for the single-archive mode of verify-offline.sh. The archive
# names sort in the order release_archive_inventory.sh lists them, which the build compares with
# the provenance summary.
build_two_asset_kit() {
  local temp_dir="$1"
  setup_success_fixture "$temp_dir"
  TWO_LINUX="$SUCCESS_ASSET_NAME"
  TWO_DARWIN="assay-v9.9.9-aarch64-apple-darwin.tar.gz"
  printf 'darwin-bytes\n' >"$SUCCESS_ASSETS_DIR/$TWO_DARWIN"
  local darwin_digest two_summary
  darwin_digest="$(compute_sha256 "$SUCCESS_ASSETS_DIR/$TWO_DARWIN")"
  two_summary="$temp_dir/release-provenance.two.json"
  jq --arg name "$TWO_DARWIN" --arg digest "$darwin_digest" '
    .assets += [(.assets[0] | .name = $name | .sha256 = $digest
                 | .raw_attestation_file = ($name + ".attestation.json"))]
    | .assets |= sort_by(.name)
  ' "$SUCCESS_SUMMARY" >"$two_summary"
  write_summary_sha "$two_summary" "$SUCCESS_SUMMARY_SHA"

  local out_archive="$temp_dir/release/two-asset-proof-kit.tar.gz"
  FAKE_GH_LOG="$SUCCESS_GH_LOG" \
  FAKE_TRUSTED_ROOT_CONTENT="$SUCCESS_TRUSTED_ROOT" \
  FAKE_DOWNLOAD_CONTENT="$SUCCESS_BUNDLE" \
  FAKE_DOWNLOAD_FILENAME="sha256:1234.jsonl" \
  FAKE_DOWNLOAD_MODE="single" \
  GH_BIN="$SUCCESS_FAKE_GH" \
  ASSETS_DIR="$SUCCESS_ASSETS_DIR" \
  PROVENANCE_SUMMARY="$two_summary" \
  PROVENANCE_SUMMARY_SHA256="$SUCCESS_SUMMARY_SHA" \
  OUT_ARCHIVE="$out_archive" \
  VERSION="v9.9.9" \
  bash "$SCRIPT"

  local extract_dir="$temp_dir/two-extract"
  mkdir -p "$extract_dir"
  tar -xzf "$out_archive" -C "$extract_dir"
  TWO_KIT="$extract_dir/release-proof-kit"
  test "$(jq -r '.assets | length' "$TWO_KIT/manifest.json")" = 2

  # What a consumer on one platform has: one archive, not the other.
  TWO_ONE_DIR="$temp_dir/one-platform"
  mkdir -p "$TWO_ONE_DIR"
  cp "$SUCCESS_ASSETS_DIR/$TWO_LINUX" "$TWO_ONE_DIR/"
}

# Runs the kit's verify-offline.sh with the fake gh; leaves the gh log in $1 and returns its status.
verify_offline() {
  local log="$1"
  shift
  : >"$log"
  FAKE_GH_LOG="$log" GH_BIN="$SUCCESS_FAKE_GH" JQ_BIN="jq" \
    "$TWO_KIT/verify-offline.sh" "$@"
}

expect_refused_without_verify() {
  local label="$1"
  shift
  local log="$TEST_TEMP_DIR/refused.log"
  if verify_offline "$log" "$@" >/dev/null 2>&1; then
    echo "expected verify-offline.sh to refuse: $label" >&2
    exit 1
  fi
  if grep -F 'attestation verify' "$log" >/dev/null; then
    echo "verify-offline.sh called gh attestation verify before refusing: $label" >&2
    exit 1
  fi
}

run_assets_dir_still_requires_every_archive_case() {
  local log="$TEST_TEMP_DIR/all-mode.log"
  verify_offline "$log" --assets-dir "$SUCCESS_ASSETS_DIR"
  test "$(grep -c 'attestation verify' "$log")" = 2
  if verify_offline "$log" --assets-dir "$TWO_ONE_DIR" >/dev/null 2>&1; then
    echo "expected --assets-dir with one of two archives to fail" >&2
    exit 1
  fi
}

run_single_asset_case() {
  local log="$TEST_TEMP_DIR/single.log"
  verify_offline "$log" --asset "$TWO_ONE_DIR/$TWO_LINUX"

  test "$(grep -c 'attestation verify' "$log")" = 1
  local line
  line="$(grep -F 'attestation verify' "$log")"
  case "$line" in
    "attestation verify $TWO_ONE_DIR/$TWO_LINUX "*) ;;
    *)
      echo "single-archive verify did not name the given archive: $line" >&2
      exit 1
      ;;
  esac
  for expected in \
    "--bundle $TWO_KIT/bundles/$TWO_LINUX.jsonl" \
    "--custom-trusted-root $TWO_KIT/trusted_root.jsonl" \
    '--repo Rul1an/assay' \
    '--signer-workflow Rul1an/assay/.github/workflows/release.yml' \
    '--cert-oidc-issuer https://token.actions.githubusercontent.com' \
    '--source-ref refs/tags/v9.9.9' \
    '--source-digest abc123def456' \
    '--predicate-type https://slsa.dev/provenance/v1' \
    '--deny-self-hosted-runners'; do
    case "$line" in
      *" $expected"*) ;;
      *)
        echo "single-archive verify lacks $expected: $line" >&2
        exit 1
        ;;
    esac
  done
  if grep -F "$TWO_DARWIN" "$log" >/dev/null; then
    echo "single-archive verify touched the other archive" >&2
    exit 1
  fi

  grep -F -- '--asset' "$TWO_KIT/README.md" >/dev/null
}

run_single_asset_refusals_case() {
  printf 'not-a-release\n' >"$TWO_ONE_DIR/unlisted.tar.gz"
  expect_refused_without_verify "archive not listed in the manifest" \
    --asset "$TWO_ONE_DIR/unlisted.tar.gz"
  # The bundle lookup would also stop on an unlisted name, silently. Pin the refusal that says why.
  local unlisted_err="$TEST_TEMP_DIR/unlisted.err"
  verify_offline "$TEST_TEMP_DIR/unlisted.log" --asset "$TWO_ONE_DIR/unlisted.tar.gz" \
    >/dev/null 2>"$unlisted_err" || true
  grep -F "archive is not listed in this proof kit's manifest: unlisted.tar.gz" "$unlisted_err" >/dev/null || {
    echo "an unlisted archive was refused without saying it is not listed" >&2
    exit 1
  }
  expect_refused_without_verify "archive path that does not exist" \
    --asset "$TWO_ONE_DIR/$TWO_DARWIN"
  expect_refused_without_verify "--asset together with --assets-dir" \
    --asset "$TWO_ONE_DIR/$TWO_LINUX" --assets-dir "$SUCCESS_ASSETS_DIR"
  expect_refused_without_verify "--asset given twice" \
    --asset "$TWO_ONE_DIR/$TWO_LINUX" --asset "$SUCCESS_ASSETS_DIR/$TWO_DARWIN"
  expect_refused_without_verify "--asset without a value" --asset

  local log="$TEST_TEMP_DIR/single-fail.log"
  if FAKE_VERIFY_FAIL=1 verify_offline "$log" --asset "$TWO_ONE_DIR/$TWO_LINUX" >/dev/null 2>&1; then
    echo "expected a failing attestation verify to fail single-archive mode" >&2
    exit 1
  fi
  grep -F 'attestation verify' "$log" >/dev/null
}

cleanup() {
  if [ -n "$TEST_TEMP_DIR" ]; then
    rm -rf "$TEST_TEMP_DIR"
  fi
}

main() {
  TEST_TEMP_DIR="$(mktemp -d)"
  trap cleanup EXIT

  run_success_case "$TEST_TEMP_DIR"
  run_relative_assets_dir_normalization_case "$TEST_TEMP_DIR"
  run_asset_set_mismatch_case "$TEST_TEMP_DIR"
  run_missing_bundle_case "$TEST_TEMP_DIR"
  run_trusted_root_failure_case "$TEST_TEMP_DIR"

  local two_dir="$TEST_TEMP_DIR/two-asset"
  mkdir -p "$two_dir"
  build_two_asset_kit "$two_dir"
  run_assets_dir_still_requires_every_archive_case
  run_single_asset_case
  run_single_asset_refusals_case

  echo "release proof kit build contract tests: PASS"
}

main "$@"
