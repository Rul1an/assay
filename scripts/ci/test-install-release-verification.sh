#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
INSTALLER="${INSTALLER:-$ROOT/scripts/install.sh}"
HOOK_CHECKER="${HOOK_CHECKER:-$ROOT/scripts/ci/check-install-release-verification-hook.sh}"
MODE="${1:-}"
TEST_TMP=""

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

compute_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  else
    shasum -a 256 "$file" | awk '{print $1}'
  fi
}

assert_precommit_wiring() {
  bash "$HOOK_CHECKER"

  local mutation_dir="$TEST_TMP/hook-mutations"
  mkdir -p "$mutation_dir"
  python3 - "$ROOT/.pre-commit-config.yaml" "$mutation_dir" <<'PY'
import sys
from pathlib import Path

source = Path(sys.argv[1]).read_text(encoding="utf-8")
dest = Path(sys.argv[2])
hook_pos = source.index("      - id: install-release-verification-self-test\n")
owner_pos = source.rfind("  - repo: local\n", 0, hook_pos)
if owner_pos < 0:
    raise SystemExit("test mutation wrong-owner could not find owning repo")
wrong_owner = (
    source[:owner_pos]
    + "  - repo: https://example.invalid/hooks\n"
    + source[owner_pos + len("  - repo: local\n"):]
)
mutations = {
    "wrong-owner": wrong_owner,
    "comment-decoy-entry": source.replace(
        "entry: bash scripts/ci/test-install-release-verification.sh",
        "entry: true # entry: bash scripts/ci/test-install-release-verification.sh",
        1,
    ),
    "empty-selector": source.replace(
        "files: ^(scripts/install\\.sh|scripts/ci/(check-install-release-verification-hook|test-install-release-verification)\\.sh|README\\.md|\\.pre-commit-config\\.yaml)$",
        "files: ^$",
        1,
    ),
    "manual-stage": source.replace(
        "      - id: install-release-verification-self-test\n"
        "        name: installer release verification contract\n"
        "        entry: bash scripts/ci/test-install-release-verification.sh\n"
        "        language: system\n"
        "        pass_filenames: false\n"
        "        stages: [pre-commit]\n",
        "      - id: install-release-verification-self-test\n"
        "        name: installer release verification contract\n"
        "        entry: bash scripts/ci/test-install-release-verification.sh\n"
        "        language: system\n"
        "        pass_filenames: false\n"
        "        stages: [manual]\n",
        1,
    ),
}
for name, text in mutations.items():
    if text == source:
        raise SystemExit(f"test mutation {name} did not apply")
    (dest / f"{name}.yaml").write_text(text, encoding="utf-8")
PY
  local mutated
  for mutated in "$mutation_dir"/*.yaml; do
    if PRECOMMIT_CONFIG="$mutated" bash "$HOOK_CHECKER" >/dev/null 2>&1; then
      fail "hook checker accepted mutation $(basename "$mutated")"
    fi
  done
}

make_fixture() {
  local root="$1"
  local target="$2"
  local version="${3:-v5.5.2}"
  # Releases from v6.9.0 pack assay-mcp-server beside assay; earlier ones do not. Each fixture
  # says which it is, so a missing server is a case the test chooses, never an accident.
  local server="${4:-no-server}"
  local archive_name="assay-${version}-${target}.tar.gz"
  local archive="$root/$archive_name"
  local payload_root="$root/payload-${version}-${target}"
  local payload="$payload_root/assay-${version}-${target}"

  mkdir -p "$payload"
  cat > "$payload/assay" <<EOF
#!/bin/sh
echo 'assay ${version#v} fixture'
EOF
  chmod +x "$payload/assay"
  case "$server" in
    server)
      cat > "$payload/assay-mcp-server" <<EOF
#!/bin/sh
echo 'assay-mcp-server ${version#v} fixture'
EOF
      chmod +x "$payload/assay-mcp-server"
      ;;
    no-server) ;;
    *) fail "test bug: make_fixture server flag must be server or no-server, got $server" ;;
  esac
  tar -C "$payload_root" -czf "$archive" "assay-${version}-${target}"
  printf '%s  %s\n' "$(compute_sha256 "$archive")" "$archive_name" > "${archive}.sha256"
}

make_uname_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/uname" <<'EOF'
#!/bin/sh
case "$1" in
  -s) printf '%s\n' "${FAKE_OS:-Linux}" ;;
  -m) printf '%s\n' x86_64 ;;
  *) exit 2 ;;
esac
EOF
  chmod +x "$bin_dir/uname"
}

# The Windows release is a zip with assay.exe (and from v6.9.0 assay-mcp-server.exe) under one
# top-level directory, the layout release.yml packs.
make_zip_fixture() {
  local root="$1"
  local version="${2:-v5.5.2}"
  local target=x86_64-pc-windows-msvc
  local archive_name="assay-${version}-${target}.zip"
  python3 - "$root/$archive_name" "assay-${version}-${target}" "${version#v}" <<'PY'
import sys, zipfile
archive, top, version = sys.argv[1:]
with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as handle:
    handle.writestr(f"{top}/assay.exe", f"assay {version} windows fixture\n")
PY
  printf '%s  %s\n' "$(compute_sha256 "$root/$archive_name")" "$archive_name" > "$root/${archive_name}.sha256"
}

# GitHub's windows-2025 image from 2026-12-13 has no unzip in Git Bash. This stub stands for that
# host: if the installer still reaches for unzip, the install fails and the call is logged.
make_unzip_absent_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/unzip" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >> "$UNZIP_LOG"
echo 'unzip: not on this host' >&2
exit 127
EOF
  chmod +x "$bin_dir/unzip"
}

# Windows PowerShell's Expand-Archive, reduced to what the installer relies on: it reads the
# archive named by ASSAY_ARCHIVE, extracts into the current directory, refuses to overwrite and
# refuses entries outside it. Any other invocation fails, so the test pins the exact command.
make_powershell_stub() {
  local bin_dir="$1"
  local name="${2:-powershell.exe}"
  cat > "$bin_dir/$name" <<'EOF'
#!/bin/sh
{
  printf 'argc=%s\n' "$#"
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
  printf 'ASSAY_ARCHIVE=%s\n' "${ASSAY_ARCHIVE-<unset>}"
} >> "$PS_LOG"
[ "$#" -eq 5 ] && [ "$1" = -NoLogo ] && [ "$2" = -NoProfile ] && [ "$3" = -NonInteractive ] \
  && [ "$4" = -Command ] \
  && [ "$5" = '$ErrorActionPreference = "Stop"; Expand-Archive -LiteralPath $env:ASSAY_ARCHIVE -DestinationPath .' ] \
  || { echo 'powershell stub: unexpected invocation' >&2; exit 64; }
if [ "${PS_FAIL:-0}" = 1 ]; then
  echo 'Expand-Archive: The archive file is not valid.' >&2
  exit 1
fi
exec python3 - "$ASSAY_ARCHIVE" <<'PY'
import os, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as handle:
    for info in handle.infolist():
        path = os.path.normpath(info.filename)
        if path.startswith("..") or os.path.isabs(path):
            sys.exit(f"Expand-Archive: entry outside the destination: {info.filename}")
        if os.path.exists(path):
            sys.exit(f"Expand-Archive: {path} already exists")
    handle.extractall(".")
PY
EOF
  chmod +x "$bin_dir/$name"
}

# The stub answers the way real curl does under `-f --max-filesize -w '%{http_code}'`, measured
# against a local server with curl 8.7.1: a missing asset prints 404 and exits 22, a body over
# the cap prints its status and exits 63, a refused connection prints 000 and exits 7.
make_curl_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/curl" <<'EOF'
#!/bin/sh
set -eu

out=""
wants_status=0
max_filesize=""
url=""
answer() {
  if [ "$wants_status" -eq 1 ]; then
    printf '%s' "$1"
  fi
  exit "$2"
}
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o)
      out="$2"
      shift 2
      ;;
    -w)
      wants_status=1
      shift 2
      ;;
    --max-filesize)
      max_filesize="$2"
      shift 2
      ;;
    -*)
      shift
      ;;
    *)
      url="$1"
      shift
      ;;
  esac
done

printf '%s\n' "$url" >> "$CURL_LOG"
case "$url" in
  *.zip.sha256)
    printf '%s\n' "${max_filesize:-none}" >> "$CURL_LIMIT_LOG"
    cp "$FIXTURE_DIR/$(basename "${url%.sha256}").sha256" "$out"
    ;;
  *.zip)
    cp "$FIXTURE_DIR/$(basename "$url")" "$out"
    ;;
  *.tar.gz.sha256)
    asset_name="$(basename "${url%.sha256}")"
    fixture_archive="$FIXTURE_DIR/$asset_name"
    fixture_sidecar="${fixture_archive}.sha256"
    printf '%s\n' "${max_filesize:-none}" >> "$CURL_LIMIT_LOG"
    case "${CURL_MODE:-ok}" in
      missing-sidecar) answer 404 22 ;;
      malformed-sidecar) printf '%s\n' 'not-a-sidecar' > "$out" ;;
      wrong-asset-sidecar)
        # Another release's sidecar: the same length as the selected one, so it fits the cap
        # and reaches the check that it names the selected archive.
        digest="$(cut -d' ' -f1 "$fixture_sidecar")"
        printf '%s  %s\n' "$digest" 'assay-v5.5.3-x86_64-unknown-linux-gnu.tar.gz' > "$out"
        ;;
      trailing-garbage)
        cat "$fixture_sidecar" > "$out"
        printf '%s' 'garbage' >> "$out"
        ;;
      oversized-sidecar)
        if [ -n "$max_filesize" ] && [ "$max_filesize" -lt 4096 ]; then
          dd if=/dev/zero bs=1 count="$max_filesize" 2>/dev/null | tr '\000' a > "$out"
          answer 200 63
        fi
        dd if=/dev/zero bs=1 count=4096 2>/dev/null | tr '\000' a > "$out"
        ;;
      mismatch)
        printf '%064d  %s\n' 0 "$asset_name" > "$out"
        ;;
      *) cp "$fixture_sidecar" "$out" ;;
    esac
    ;;
  *.tar.gz)
    cp "$FIXTURE_DIR/$(basename "$url")" "$out"
    if [ "${CURL_MODE:-ok}" = block-after-archive ]; then
      : > "$SIGNAL_MARKER"
      /bin/sleep 2
    fi
    ;;
  */checksums.txt)
    printf '%s\n' "${max_filesize:-none}" >> "$CURL_LIMIT_LOG"
    version="$(printf '%s\n' "$url" | awk -F/ '{print $(NF-1)}')"
    manifest="$FIXTURE_DIR/checksums.txt"
    if [ -f "$FIXTURE_DIR/manifests/$version/checksums.txt" ]; then
      manifest="$FIXTURE_DIR/manifests/$version/checksums.txt"
    fi
    case "${CURL_MODE:-ok}" in
      missing-manifest) answer 404 22 ;;
      network-failure) answer 000 7 ;;
      manifest-over-cap-undeclared)
        # curl before 8.4 enforces --max-filesize only against a declared Content-Length, so a
        # body sent without one arrives whole and curl exits 0: a signed manifest followed by
        # padding past the cap.
        cp "$manifest" "$out"
        dd if=/dev/zero bs=1024 count=65 2>/dev/null | tr '\000' '#' >> "$out"
        ;;
      *) cp "$manifest" "$out" ;;
    esac
    ;;
  */checksums.txt.sigstore.json)
    printf '%s\n' "${max_filesize:-none}" >> "$CURL_LIMIT_LOG"
    case "${CURL_MODE:-ok}" in
      missing-bundle) answer 404 22 ;;
      network-failure) answer 000 7 ;;
      *)
        version="$(printf '%s\n' "$url" | awk -F/ '{print $(NF-1)}')"
        if [ -f "$FIXTURE_DIR/manifests/$version/checksums.txt.sigstore.json" ]; then
          cp "$FIXTURE_DIR/manifests/$version/checksums.txt.sigstore.json" "$out"
        else
          cp "$FIXTURE_DIR/checksums.txt.sigstore.json" "$out"
        fi
        ;;
    esac
    ;;
  *)
    echo "unexpected curl URL: $url" >&2
    exit 2
    ;;
esac

if [ "$wants_status" -eq 1 ]; then
  printf '%s' 200
fi
EOF
  chmod +x "$bin_dir/curl"
}

make_gh_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/gh" <<'EOF'
#!/bin/sh
set -eu
{
  printf '%s\n' '--- invocation ---'
  printf '%s\n' "$@"
} >> "$GH_LOG"

if [ "$1" = api ]; then
  case "$2" in
    repos/Rul1an/assay/git/ref/tags/v5.5.2)
      if [ "${GH_TAG_MODE:-ok}" = invalid-digest ]; then
        printf '%s\n' 'commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
      else
        printf '%s\n' 'tag aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
      fi
      ;;
    repos/Rul1an/assay/git/tags/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa)
      printf '%s\n' 'commit bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
      ;;
    *)
      echo "unexpected gh api request: $2" >&2
      exit 2
      ;;
  esac
  exit 0
fi

if [ "$1" = attestation ] && [ "$2" = verify ]; then
  if [ "${GH_VERIFY_MODE:-ok}" = fail ]; then
    echo 'simulated attestation refusal' >&2
    exit 1
  fi
  exit 0
fi

echo "unexpected gh invocation: $*" >&2
exit 2
EOF
  chmod +x "$bin_dir/gh"
}

make_cosign_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/cosign" <<'EOF'
#!/bin/sh
set -eu
{
  printf '%s\n' '--- invocation ---'
  printf '%s\n' "$@"
} >> "$COSIGN_LOG"

if [ "$1" = version ]; then
  printf '%s\n' 'GitVersion:    v3.1.3'
  exit 0
fi

if [ "$1" = verify-blob ]; then
  if [ "${COSIGN_MODE:-ok}" = fail ]; then
    echo 'simulated signature refusal' >&2
    exit 1
  fi
  exit 0
fi

echo "unexpected cosign invocation: $*" >&2
exit 2
EOF
  chmod +x "$bin_dir/cosign"
}

make_chmod_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/chmod" <<'EOF'
#!/bin/sh
if [ "${CHMOD_MODE:-ok}" = fail ]; then
  exit 1
fi
if [ "${CHMOD_MODE:-ok}" = fail-second ]; then
  # The first chmod succeeds and leaves a marker; every later one fails.
  if [ -e "${CHMOD_MARKER:?}" ]; then
    exit 1
  fi
  : > "$CHMOD_MARKER"
fi
if [ "${CHMOD_MODE:-ok}" = block-after-directory-change ]; then
  : > "$SIGNAL_MARKER"
  while :; do
    /bin/sleep 1
  done
fi
exec /bin/chmod "$@"
EOF
  chmod +x "$bin_dir/chmod"
}

# The installer's backoff, recorded instead of waited out. The stubs above that need a real
# pause call /bin/sleep by path, so this one only ever sees the installer.
make_sleep_stub() {
  local bin_dir="$1"
  cat > "$bin_dir/sleep" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >> "${SLEEP_LOG:-/dev/null}"
EOF
  chmod +x "$bin_dir/sleep"
}

new_case() {
  local name="$1"
  local case_dir="$TEST_TMP/$name"
  mkdir -p "$case_dir/bin" "$case_dir/home" "$case_dir/install" "$case_dir/tmp"
  make_uname_stub "$case_dir/bin"
  make_curl_stub "$case_dir/bin"
  make_gh_stub "$case_dir/bin"
  make_chmod_stub "$case_dir/bin"
  make_sleep_stub "$case_dir/bin"
  printf '%s\n' 'old binary' > "$case_dir/install/assay"
  : > "$case_dir/sleep.log"
  printf '%s\n' "$case_dir"
}

run_installer() {
  local case_dir="$1"
  shift
  env -u ASSAY_COSIGN \
    HOME="$case_dir/home" \
    PATH="$case_dir/bin:/usr/bin:/bin" \
    ASSAY_VERSION=5.5.2 \
    ASSAY_INSTALL_DIR="$case_dir/install" \
    FIXTURE_DIR="$TEST_TMP" \
    CURL_LOG="$case_dir/curl.log" \
    CURL_LIMIT_LOG="$case_dir/curl-limit.log" \
    GH_LOG="$case_dir/gh.log" \
    COSIGN_LOG="$case_dir/cosign.log" \
    SLEEP_LOG="$case_dir/sleep.log" \
    "$@" \
    sh "$INSTALLER"
}

# How many times the installer asked for URLs ending in $2.
count_requests() {
  local log="$1"
  local suffix="$2"
  if [ ! -f "$log" ]; then
    printf '0\n'
    return
  fi
  awk -v suffix="$suffix" '
    { n = length($0) - length(suffix) }
    n >= 0 && substr($0, n + 1) == suffix { count++ }
    END { print count + 0 }
  ' "$log"
}

assert_old_binary() {
  local case_dir="$1"
  grep -Fx 'old binary' "$case_dir/install/assay" >/dev/null || \
    fail "verification failure replaced the existing binary in $case_dir"
}

file_mode() {
  if stat -f '%Lp' "$1" >/dev/null 2>&1; then
    stat -f '%Lp' "$1"
  else
    stat -c '%a' "$1"
  fi
}

assert_exact_gh_invocation() {
  local log="$1"
  shift
  python3 - "$log" "$@" <<'PY'
import sys
from pathlib import Path

lines = Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
expected = sys.argv[2:]
invocations = []
current = None
for line in lines:
    if line == "--- invocation ---":
        if current is not None:
            invocations.append(current)
        current = []
    elif current is not None:
        current.append(line)
if current is not None:
    invocations.append(current)
def matches(actual):
    if len(actual) != len(expected):
        return False
    for observed, wanted in zip(actual, expected):
        if wanted == "<ARCHIVE>":
            if Path(observed).name != "assay-v5.5.2-x86_64-unknown-linux-gnu.tar.gz":
                return False
        elif observed != wanted:
            return False
    return True

attestation_invocations = [
    invocation for invocation in invocations
    if invocation[:2] == ["attestation", "verify"]
]
match_count = sum(matches(invocation) for invocation in attestation_invocations)
if match_count != 1 or len(attestation_invocations) != 1:
    raise SystemExit(
        f"expected exactly one gh invocation {expected!r}, found {match_count}; "
        f"observed={invocations!r}"
    )
PY
}

assert_extra_attestation_invocation_is_rejected() {
  local source_log="$1"
  local extra_log="$2"
  cp "$source_log" "$extra_log"
  cat >> "$extra_log" <<'EOF'
--- invocation ---
attestation
verify
/tmp/evil.tar.gz
--repo
evil/repo
--signer-workflow
evil/workflow
EOF
  if assert_exact_gh_invocation "$extra_log" \
    attestation verify '<ARCHIVE>' \
    --repo Rul1an/assay \
    --signer-workflow Rul1an/assay/.github/workflows/release.yml \
    --cert-oidc-issuer https://token.actions.githubusercontent.com \
    --predicate-type https://slsa.dev/provenance/v1 \
    --source-digest bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
    --deny-self-hosted-runners >/dev/null 2>&1; then
    fail 'exact gh invocation guard accepted an additional attestation call'
  fi
}

# On Windows the archive is opened with PowerShell, which every supported Windows ships, so a host
# without unzip installs the release. unzip is never called.
assert_windows_extracts_with_powershell() {
  local shell_name="$1"
  local case_dir
  case_dir="$(new_case "windows-powershell-$shell_name")"
  make_unzip_absent_stub "$case_dir/bin"
  make_powershell_stub "$case_dir/bin" "$shell_name"
  : > "$case_dir/unzip.log"
  : > "$case_dir/ps.log"
  run_installer "$case_dir" FAKE_OS=MINGW64_NT-10.0-26100 UNZIP_LOG="$case_dir/unzip.log" PS_LOG="$case_dir/ps.log" \
    > "$case_dir/stdout" 2> "$case_dir/stderr" || {
      cat "$case_dir/stderr" >&2
      fail "windows install without unzip failed ($shell_name)"
    }
  grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null || fail 'windows install did not verify the archive checksum'
  grep -Fx 'assay 5.5.2 windows fixture' "$case_dir/install/assay.exe" >/dev/null || fail "windows install did not activate assay.exe ($shell_name)"
  test ! -s "$case_dir/unzip.log" || fail 'windows install still called unzip'
  grep -Fx 'ASSAY_ARCHIVE=assay-v5.5.2-x86_64-pc-windows-msvc.zip' "$case_dir/ps.log" >/dev/null || \
    fail 'powershell did not receive the verified archive name through ASSAY_ARCHIVE'
  test "$(grep -c '^argc=' "$case_dir/ps.log")" -eq 1 || fail 'windows install did not call powershell exactly once'
  grep -Fx 'https://github.com/Rul1an/assay/releases/download/v5.5.2/assay-v5.5.2-x86_64-pc-windows-msvc.zip' "$case_dir/curl.log" >/dev/null || \
    fail 'windows install did not download the zip asset'
}

# A zip PowerShell cannot open is refused with that reason, and nothing is activated.
assert_windows_extraction_failure_refuses() {
  local case_dir
  case_dir="$(new_case windows-extraction-failure)"
  make_unzip_absent_stub "$case_dir/bin"
  make_powershell_stub "$case_dir/bin" powershell.exe
  : > "$case_dir/unzip.log"
  : > "$case_dir/ps.log"
  if run_installer "$case_dir" FAKE_OS=MINGW64_NT-10.0-26100 UNZIP_LOG="$case_dir/unzip.log" PS_LOG="$case_dir/ps.log" PS_FAIL=1 \
    > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'windows install succeeded although PowerShell could not extract the archive'
  fi
  grep -F 'PowerShell could not extract assay-v5.5.2-x86_64-pc-windows-msvc.zip' "$case_dir/stdout" >/dev/null || \
    fail 'windows extraction failure did not name the archive'
  test ! -e "$case_dir/install/assay.exe" || fail 'windows extraction failure activated assay.exe'
}

# Without PowerShell there is no way to open the zip: the install refuses with that reason and
# activates nothing.
assert_windows_without_powershell_refuses() {
  local case_dir
  case_dir="$(new_case windows-no-powershell)"
  make_unzip_absent_stub "$case_dir/bin"
  : > "$case_dir/unzip.log"
  if run_installer "$case_dir" FAKE_OS=MINGW64_NT-10.0-26100 UNZIP_LOG="$case_dir/unzip.log" \
    > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'windows install without PowerShell succeeded'
  fi
  grep -F 'PowerShell is required to extract the Windows archive' "$case_dir/stdout" >/dev/null || \
    fail 'windows install without PowerShell did not name the missing extractor'
  test ! -e "$case_dir/install/assay.exe" || fail 'windows install without PowerShell activated assay.exe'
  test ! -s "$case_dir/unzip.log" || fail 'windows install without PowerShell fell back to unzip'
}

assert_default_success() {
  local os="$1"
  local label="$2"
  local target archive_name expected_sidecar_bytes
  local case_dir
  case_dir="$(new_case "default-success-$label")"
  run_installer "$case_dir" FAKE_OS="$os" > "$case_dir/stdout" 2> "$case_dir/stderr"
  grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null || fail 'default install did not report checksum_verified'
  grep -F 'cosign_not_installed' "$case_dir/stdout" >/dev/null || fail 'default install did not say signed-manifest verification was skipped because cosign is not installed'
  if grep -F 'signed_manifest_verified' "$case_dir/stdout" >/dev/null; then
    fail 'install without cosign claimed signed_manifest_verified'
  fi
  grep -F 'provenance_not_requested' "$case_dir/stdout" >/dev/null || fail 'default install did not report provenance_not_requested'
  if grep -F 'provenance_verified' "$case_dir/stdout" >/dev/null; then
    fail 'checksum-only install claimed provenance_verified'
  fi
  grep -F 'assay 5.5.2 fixture' "$case_dir/install/assay" >/dev/null || fail 'default install did not activate fixture'
  test "$(file_mode "$case_dir/install/assay")" = 755 || fail 'activated binary mode is not exactly 0755'
  test "$(wc -l < "$case_dir/curl.log" | tr -d ' ')" -eq 2 || fail 'default install did not fetch exactly archive and sidecar'
  case "$os" in
    Linux) target=x86_64-unknown-linux-gnu ;;
    Darwin) target=x86_64-apple-darwin ;;
    *) fail "test bug: unsupported fixture OS $os" ;;
  esac
  archive_name="assay-v5.5.2-${target}.tar.gz"
  expected_sidecar_bytes=$((64 + 2 + ${#archive_name} + 1))
  grep -Fx "$expected_sidecar_bytes" "$case_dir/curl-limit.log" >/dev/null || \
    fail 'sidecar download did not apply its exact pre-materialization byte ceiling'
  test ! -s "$case_dir/gh.log" || fail 'default install invoked gh'
}

# A release that packs assay-mcp-server installs it beside assay, from the same verified archive
# and through the same same-directory candidate, so a user does not fetch that archive twice.
assert_server_installed_beside_assay() {
  local case_dir
  case_dir="$(new_case server-beside-assay)"
  printf '%s\n' 'old server' > "$case_dir/install/assay-mcp-server"
  run_installer "$case_dir" ASSAY_VERSION=8.1.0 > "$case_dir/stdout" 2> "$case_dir/stderr" || {
    cat "$case_dir/stderr" >&2
    fail 'v8.1.0 install with a packed server failed'
  }
  grep -F 'assay 8.1.0 fixture' "$case_dir/install/assay" >/dev/null || \
    fail 'v8.1.0 install did not activate assay'
  grep -F 'assay-mcp-server 8.1.0 fixture' "$case_dir/install/assay-mcp-server" >/dev/null || \
    fail 'v8.1.0 install did not install assay-mcp-server beside assay'
  test "$(file_mode "$case_dir/install/assay-mcp-server")" = 755 || \
    fail 'installed assay-mcp-server mode is not exactly 0755'
  grep -F "assay-mcp-server installed to: $case_dir/install/assay-mcp-server" "$case_dir/stdout" >/dev/null || \
    fail 'v8.1.0 install did not report where assay-mcp-server went'
  test "$(count_requests "$case_dir/curl.log" '.tar.gz')" -eq 1 || \
    fail 'v8.1.0 install did not fetch the archive exactly once'
  if find "$case_dir/install" -name '.assay*.install.*' -print -quit | grep -q .; then
    fail 'v8.1.0 install left a same-directory candidate behind'
  fi
}

# Every release from v6.9.0 packs the server, so an archive without it is malformed: the install
# refuses before activating anything, and the binaries already installed stay.
assert_missing_packed_server_is_refused() {
  local case_dir
  case_dir="$(new_case missing-packed-server)"
  printf '%s\n' 'old server' > "$case_dir/install/assay-mcp-server"
  if run_installer "$case_dir" ASSAY_VERSION=6.9.0 > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'v6.9.0 archive without assay-mcp-server was installed'
  fi
  grep -F 'Could not find assay-mcp-server after extraction' "$case_dir/stdout" "$case_dir/stderr" >/dev/null || \
    fail 'v6.9.0 refusal did not name the missing assay-mcp-server'
  assert_old_binary "$case_dir"
  grep -Fx 'old server' "$case_dir/install/assay-mcp-server" >/dev/null || \
    fail 'v6.9.0 refusal replaced the existing assay-mcp-server'
  if find "$case_dir/install" -name '.assay*.install.*' -print -quit | grep -q .; then
    fail 'v6.9.0 refusal left a same-directory candidate behind'
  fi
}

# Releases before v6.9.0 never packed the server. Installing one still succeeds, says the server
# was not installed and why, and creates no server file.
assert_unpacked_server_is_reported_not_installed() {
  local version="$1"
  local case_dir
  case_dir="$(new_case "unpacked-server-$version")"
  run_installer "$case_dir" ASSAY_VERSION="$version" > "$case_dir/stdout" 2> "$case_dir/stderr" || {
    cat "$case_dir/stderr" >&2
    fail "v$version install without a packed server failed"
  }
  grep -F "assay $version fixture" "$case_dir/install/assay" >/dev/null || \
    fail "v$version install did not activate assay"
  grep -F "assay-mcp-server not installed: v$version archives do not pack it" "$case_dir/stdout" >/dev/null || \
    fail "v$version install did not say assay-mcp-server was not installed"
  test ! -e "$case_dir/install/assay-mcp-server" || \
    fail "v$version install created assay-mcp-server"
}

# Preparing the server candidate can fail after the assay candidate is ready. Neither binary is
# activated and neither candidate is left behind.
assert_server_preparation_failure_preserves_both() {
  local case_dir
  case_dir="$(new_case server-preparation-failure)"
  printf '%s\n' 'old server' > "$case_dir/install/assay-mcp-server"
  if run_installer "$case_dir" ASSAY_VERSION=8.1.0 CHMOD_MODE=fail-second \
    CHMOD_MARKER="$case_dir/chmod-first" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'installer succeeded after the server candidate could not be prepared'
  fi
  test -e "$case_dir/chmod-first" || \
    fail 'server preparation case never reached the first chmod'
  assert_old_binary "$case_dir"
  grep -Fx 'old server' "$case_dir/install/assay-mcp-server" >/dev/null || \
    fail 'failed server preparation replaced the existing assay-mcp-server'
  if find "$case_dir/install" -name '.assay*.install.*' -print -quit | grep -q .; then
    fail 'failed server preparation left a same-directory candidate behind'
  fi
}

assert_relative_install_dir_resolves_from_invocation_directory() {
  local case_dir
  case_dir="$(new_case relative-install-dir)"
  (
    cd "$case_dir"
    run_installer "$case_dir" ASSAY_INSTALL_DIR=relative-install > "$case_dir/stdout" 2> "$case_dir/stderr"
  )
  grep -F 'assay 5.5.2 fixture' "$case_dir/relative-install/assay" >/dev/null || \
    fail 'relative ASSAY_INSTALL_DIR did not resolve from the invocation directory'
}

assert_relative_tmpdir_cleans_after_success() {
  local case_dir
  case_dir="$(new_case relative-tmpdir-success)"
  mkdir -p "$case_dir/relative-tmp"
  (
    cd "$case_dir"
    run_installer "$case_dir" TMPDIR=relative-tmp > "$case_dir/stdout" 2> "$case_dir/stderr"
  )
  grep -F 'assay 5.5.2 fixture' "$case_dir/install/assay" >/dev/null || \
    fail 'relative TMPDIR install did not activate fixture'
  if find "$case_dir/relative-tmp" -mindepth 1 -print -quit | grep -q .; then
    fail 'successful install left scratch under relative TMPDIR'
  fi
}

assert_activation_failure_preserves_binary() {
  local case_dir
  case_dir="$(new_case activation-failure)"
  if run_installer "$case_dir" CHMOD_MODE=fail > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'installer succeeded after candidate preparation failed'
  fi
  assert_old_binary "$case_dir"
  if find "$case_dir/install" -name '.assay.install.*' -print -quit | grep -q .; then
    fail 'failed activation left a same-directory candidate behind'
  fi
}

assert_signal_stops_before_next_network_step() {
  local signal="$1"
  local expected_rc="$2"
  local label="$3"
  local tmp_mode="${4:-absolute}"
  local signal_stage="${5:-download}"
  local case_dir marker rc tmpdir_value tmpdir_path curl_mode chmod_mode expected_requests
  case_dir="$(new_case "signal-$label")"
  marker="$case_dir/archive-downloaded"
  tmpdir_value="$case_dir/tmp"
  tmpdir_path="$case_dir/tmp"
  if [ "$tmp_mode" = relative ]; then
    tmpdir_value=relative-tmp
    tmpdir_path="$case_dir/relative-tmp"
    mkdir -p "$tmpdir_path"
  fi
  curl_mode=block-after-archive
  chmod_mode=ok
  expected_requests=1
  if [ "$signal_stage" = after-directory-change ]; then
    curl_mode=ok
    chmod_mode=block-after-directory-change
    expected_requests=2
  fi

  env -u ASSAY_COSIGN \
    HOME="$case_dir/home" \
    PATH="$case_dir/bin:/usr/bin:/bin" \
    ASSAY_VERSION=5.5.2 \
    ASSAY_INSTALL_DIR="$case_dir/install" \
    FIXTURE_DIR="$TEST_TMP" \
    CURL_LOG="$case_dir/curl.log" \
    CURL_LIMIT_LOG="$case_dir/curl-limit.log" \
    GH_LOG="$case_dir/gh.log" \
    CURL_MODE="$curl_mode" \
    CHMOD_MODE="$chmod_mode" \
    SIGNAL_MARKER="$marker" \
    TMPDIR="$tmpdir_value" \
    python3 - "$INSTALLER" "$marker" "$case_dir/stdout" "$case_dir/stderr" "$case_dir/rc" "$signal" "$case_dir" "$signal_stage" <<'PY'
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

installer, marker, stdout_path, stderr_path, rc_path, signal_name, cwd, stage = sys.argv[1:]
signal_group = stage == "after-directory-change"
with open(stdout_path, "wb") as stdout, open(stderr_path, "wb") as stderr:
    proc = subprocess.Popen(
        ["sh", installer],
        stdout=stdout,
        stderr=stderr,
        env=os.environ.copy(),
        cwd=cwd,
        start_new_session=signal_group,
    )
    for _ in range(100):
        if Path(marker).is_file():
            break
        time.sleep(0.02)
    else:
        proc.kill()
        proc.wait()
        raise SystemExit("signal test did not reach the bounded archive-download witness")
    signal_number = getattr(signal, f"SIG{signal_name}")
    if signal_group:
        os.killpg(proc.pid, signal_number)
    else:
        os.kill(proc.pid, signal_number)
    rc = proc.wait(timeout=10)
Path(rc_path).write_text(f"{rc}\n", encoding="utf-8")
PY
  rc="$(cat "$case_dir/rc")"
  test "$rc" -eq "$expected_rc" || fail "$signal exited $rc, expected $expected_rc"
  assert_old_binary "$case_dir"
  test "$(wc -l < "$case_dir/curl.log" | tr -d ' ')" -eq "$expected_requests" || \
    fail "$signal allowed the installer to continue to another network step"
  if find "$tmpdir_path" -mindepth 1 -print -quit | grep -q .; then
    fail "$signal left installer scratch residue ($tmp_mode TMPDIR, $signal_stage stage)"
  fi
}

assert_checksum_failure_preserves_binary() {
  local mode="$1"
  local expected_error
  case "$mode" in
    mismatch) expected_error='Archive checksum mismatch' ;;
    missing-sidecar|oversized-sidecar) expected_error='Download failed' ;;
    malformed-sidecar) expected_error='Checksum sidecar must contain exactly one newline-terminated record' ;;
    wrong-asset-sidecar) expected_error='Checksum sidecar does not name the selected archive' ;;
    # Past the 111-byte cap: refused when it is downloaded, before the record is parsed.
    trailing-garbage) expected_error='response over the 111-byte limit' ;;
    *) fail "test bug: no expected error for checksum mode $mode" ;;
  esac
  local case_dir
  case_dir="$(new_case "checksum-$mode")"
  if run_installer "$case_dir" CURL_MODE="$mode" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail "$mode sidecar unexpectedly installed"
  fi
  if ! grep -F "$expected_error" "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "$mode failed for an unrelated reason"
  fi
  assert_old_binary "$case_dir"
  test ! -s "$case_dir/gh.log" || fail "$mode sidecar invoked gh"
}

assert_invalid_provenance_mode_refuses_before_network() {
  local value="$1"
  local label="$2"
  local case_dir
  case_dir="$(new_case "invalid-provenance-$label")"
  if run_installer "$case_dir" ASSAY_REQUIRE_PROVENANCE="$value" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail "ASSAY_REQUIRE_PROVENANCE=$label unexpectedly installed"
  fi
  assert_old_binary "$case_dir"
  test ! -s "$case_dir/curl.log" || fail "ASSAY_REQUIRE_PROVENANCE=$label reached curl"
  test ! -s "$case_dir/gh.log" || fail "ASSAY_REQUIRE_PROVENANCE=$label reached gh"
}

assert_missing_verifier_refuses() {
  local case_dir
  case_dir="$(new_case strict-missing-gh)"
  rm "$case_dir/bin/gh"
  if run_installer "$case_dir" ASSAY_REQUIRE_PROVENANCE=1 > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'strict mode installed without gh'
  fi
  assert_old_binary "$case_dir"
}

assert_strict_success() {
  local case_dir
  case_dir="$(new_case strict-success)"
  run_installer "$case_dir" ASSAY_REQUIRE_PROVENANCE=1 > "$case_dir/stdout" 2> "$case_dir/stderr"
  grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null || fail 'strict install did not report checksum_verified'
  grep -F 'provenance_verified' "$case_dir/stdout" >/dev/null || fail 'strict install did not report provenance_verified'
  if grep -F 'provenance_not_requested' "$case_dir/stdout" >/dev/null; then
    fail 'strict install reported provenance_not_requested'
  fi

  assert_exact_gh_invocation "$case_dir/gh.log" \
    attestation \
    verify \
    '<ARCHIVE>' \
    --repo \
    Rul1an/assay \
    --signer-workflow \
    Rul1an/assay/.github/workflows/release.yml \
    --cert-oidc-issuer \
    https://token.actions.githubusercontent.com \
    --predicate-type \
    https://slsa.dev/provenance/v1 \
    --source-digest \
    bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
    --deny-self-hosted-runners
}

assert_strict_failure_preserves_binary() {
  local case_dir
  case_dir="$(new_case strict-refusal)"
  if run_installer "$case_dir" ASSAY_REQUIRE_PROVENANCE=1 GH_VERIFY_MODE=fail > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'strict mode installed after attestation refusal'
  fi
  assert_old_binary "$case_dir"
  if grep -F 'provenance_verified' "$case_dir/stdout" >/dev/null; then
    fail 'strict refusal reported provenance_verified'
  fi
}

write_signed_manifest_fixture() {
  local root="$1"
  local version="${2:-v5.5.2}"
  local dest="$root/manifests/$version"
  local linux="assay-${version}-x86_64-unknown-linux-gnu.tar.gz"
  local darwin="assay-${version}-x86_64-apple-darwin.tar.gz"
  mkdir -p "$dest"
  {
    if [ -f "$root/$linux" ]; then
      printf '%s  %s\n' "$(compute_sha256 "$root/$linux")" "$linux"
    fi
    if [ -f "$root/$darwin" ]; then
      printf '%s  %s\n' "$(compute_sha256 "$root/$darwin")" "$darwin"
    fi
  } | LC_ALL=C sort >"$dest/checksums.txt"
  printf 'sigstore-bundle-fixture\n' >"$dest/checksums.txt.sigstore.json"
  if [ "$version" = "v5.5.2" ]; then
    cp "$dest/checksums.txt" "$root/checksums.txt"
    cp "$dest/checksums.txt.sigstore.json" "$root/checksums.txt.sigstore.json"
  fi
}

assert_signed_manifest_success() {
  local version="${1:-5.5.2}"
  local tag="v${version#v}"
  local case_dir
  case_dir="$(new_case "signed-manifest-success-$tag")"
  make_cosign_stub "$case_dir/bin"
  run_installer "$case_dir" ASSAY_VERSION="${tag#v}" ASSAY_COSIGN="$case_dir/bin/cosign" \
    > "$case_dir/stdout" 2> "$case_dir/stderr"
  grep -F 'signed_manifest_verified' "$case_dir/stdout" >/dev/null || \
    fail "cosign-present $tag install did not report signed_manifest_verified"
  grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null || \
    fail "cosign-present $tag install did not report checksum_verified"
  grep -F "assay ${tag#v} fixture" "$case_dir/install/assay" >/dev/null || \
    fail "cosign-present $tag install did not activate fixture"
  python3 - "$case_dir/cosign.log" "$tag" <<'PY'
import sys
from pathlib import Path

lines = Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
tag = sys.argv[2]
invocations = []
current = None
for line in lines:
    if line == "--- invocation ---":
        if current is not None:
            invocations.append(current)
        current = []
    elif current is not None:
        current.append(line)
if current is not None:
    invocations.append(current)
if len(invocations) != 2:
    raise SystemExit(f"expected version then verify-blob, found {invocations!r}")
if invocations[0] != ["version"]:
    raise SystemExit(f"expected a version probe first, found {invocations!r}")
wanted = [
    "verify-blob",
    "--bundle",
    None,
    "--certificate-identity",
    f"https://github.com/Rul1an/assay/.github/workflows/release.yml@refs/tags/{tag}",
    "--certificate-oidc-issuer",
    "https://token.actions.githubusercontent.com",
    None,
]
actual = invocations[1]
if len(actual) != len(wanted):
    raise SystemExit(f"cosign argv length {actual!r}")
for observed, expected in zip(actual, wanted):
    if expected is None:
        continue
    if observed != expected:
        raise SystemExit(f"cosign argv {actual!r}")
if Path(actual[2]).name != "checksums.txt.sigstore.json":
    raise SystemExit(f"bundle path was {actual[2]!r}")
if Path(actual[-1]).name != "checksums.txt":
    raise SystemExit(f"manifest path was {actual[-1]!r}")
PY
}

assert_signed_manifest_refusal_preserves_binary() {
  local mode="$1"
  local version="${2:-5.5.2}"
  local tag="v${version#v}"
  local expected
  case "$mode" in
    fail) expected='signed checksum manifest verification failed' ;;
    missing-bundle) expected='Download failed' ;;
    *) fail "test bug: no expected error for signed-manifest mode $mode" ;;
  esac
  local case_dir
  case_dir="$(new_case "signed-manifest-$mode-$tag")"
  make_cosign_stub "$case_dir/bin"
  if run_installer "$case_dir" ASSAY_VERSION="${tag#v}" ASSAY_COSIGN="$case_dir/bin/cosign" \
    COSIGN_MODE="$mode" CURL_MODE="$mode" \
    > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail "signed-manifest $mode $tag unexpectedly installed"
  fi
  if ! grep -F "$expected" "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "signed-manifest $mode $tag failed for an unrelated reason"
  fi
  assert_old_binary "$case_dir"
}

assert_unavailable_manifest_continues() {
  local version="${1:-5.5.2}"
  local tag="v${version#v}"
  local case_dir
  case_dir="$(new_case "signed-manifest-unavailable-$tag")"
  make_cosign_stub "$case_dir/bin"
  run_installer "$case_dir" ASSAY_VERSION="${tag#v}" ASSAY_COSIGN="$case_dir/bin/cosign" \
    CURL_MODE=missing-manifest > "$case_dir/stdout" 2> "$case_dir/stderr"
  grep -F 'signed_manifest_unavailable' "$case_dir/stdout" >/dev/null || \
    fail "$tag missing checksums.txt did not report signed_manifest_unavailable"
  grep -F 'checksums.txt_not_published' "$case_dir/stdout" >/dev/null || \
    fail "$tag missing checksums.txt did not report checksums.txt_not_published"
  grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null || \
    fail "$tag missing checksums.txt did not continue with sidecar verification"
  grep -F "assay ${tag#v} fixture" "$case_dir/install/assay" >/dev/null || \
    fail "$tag missing checksums.txt did not activate fixture"
}

assert_required_manifest_fetch_refuses() {
  local version="$1"
  local mode="$2"
  local tag="v${version#v}"
  local case_dir
  case_dir="$(new_case "required-manifest-$mode-$tag")"
  make_cosign_stub "$case_dir/bin"
  if run_installer "$case_dir" ASSAY_VERSION="${tag#v}" ASSAY_COSIGN="$case_dir/bin/cosign" \
    CURL_MODE="$mode" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail "$tag $mode unexpectedly installed without checksums.txt"
  fi
  if ! grep -F 'signed checksum verification refused' "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "$tag $mode did not refuse signed checksum verification"
  fi
  if ! grep -F 'could not be fetched' "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "$tag $mode did not say checksums.txt could not be fetched"
  fi
  if grep -F 'checksums.txt_not_published' "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "$tag $mode labeled a required-release fetch failure as not published"
  fi
  if grep -F 'checksum_verified' "$case_dir/stdout" >/dev/null; then
    fail "$tag $mode continued to sidecar verification"
  fi
  # A refused connection is transient and is asked again; a 404 is an answer and is not.
  local expected_requests expected_status requests
  case "$mode" in
    network-failure) expected_requests=4 expected_status='no HTTP response, curl exit 7' ;;
    missing-manifest) expected_requests=1 expected_status='HTTP 404, curl exit 22' ;;
    *) fail "test bug: no expected request count for manifest mode $mode" ;;
  esac
  requests="$(count_requests "$case_dir/curl.log" /checksums.txt)"
  if [ "$requests" -ne "$expected_requests" ]; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "required manifest fetch ($tag $mode) asked for checksums.txt $requests times, expected $expected_requests"
  fi
  if ! grep -F "$expected_status" "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail "required manifest fetch ($tag $mode) refusal did not report '$expected_status'"
  fi
  assert_old_binary "$case_dir"
}

# A signed manifest that arrives past its 64 KiB cap is refused before anything reads it, even
# when curl did not stop it (a body without a declared length, on curl before 8.4).
assert_manifest_over_cap_is_refused() {
  local case_dir
  case_dir="$(new_case manifest-over-cap-undeclared)"
  make_cosign_stub "$case_dir/bin"
  if run_installer "$case_dir" ASSAY_VERSION=6.6.2 ASSAY_COSIGN="$case_dir/bin/cosign" \
    CURL_MODE=manifest-over-cap-undeclared > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'manifest over its cap (undeclared length) was accepted and installed'
  fi
  if ! grep -F 'response over the 65536-byte limit' "$case_dir/stdout" "$case_dir/stderr" >/dev/null; then
    cat "$case_dir/stdout" "$case_dir/stderr" >&2
    fail 'manifest over its cap (undeclared length) was refused for an unrelated reason'
  fi
  if grep -sF 'verify-blob' "$case_dir/cosign.log" >/dev/null; then
    fail 'manifest over its cap (undeclared length) reached cosign verify-blob'
  fi
  assert_old_binary "$case_dir"
}

assert_malformed_version_refuses_before_network() {
  local value="$1"
  local label="$2"
  local case_dir
  case_dir="$(new_case "malformed-version-$label")"
  make_cosign_stub "$case_dir/bin"
  if run_installer "$case_dir" ASSAY_VERSION="$value" ASSAY_COSIGN="$case_dir/bin/cosign" \
    > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail "ASSAY_VERSION=$label unexpectedly installed"
  fi
  assert_old_binary "$case_dir"
  test ! -s "$case_dir/curl.log" || fail "ASSAY_VERSION=$label reached curl"
}

assert_invalid_cosign_override_refuses_before_network() {
  local label version case_dir value
  for label in empty missing non-executable directory; do
    for version in 5.5.2 latest; do
      case_dir="$(new_case "invalid-cosign-$label-$version")"
      value=""
      case "$label" in
        missing) value="$case_dir/absent/cosign" ;;
        directory) value="$case_dir/tmp" ;;
        non-executable)
          value="$case_dir/cosign"
          printf '#!/bin/sh\nexit 0\n' > "$value"
          chmod 644 "$value"
          ;;
      esac
      if run_installer "$case_dir" ASSAY_VERSION="$version" ASSAY_COSIGN="$value" TMPDIR="$case_dir/tmp" \
        > "$case_dir/stdout" 2> "$case_dir/stderr"; then
        fail "$label ASSAY_COSIGN unexpectedly installed ($version)"
      fi
      assert_old_binary "$case_dir"
      grep -F 'ASSAY_COSIGN' "$case_dir/stdout" "$case_dir/stderr" >/dev/null || \
        fail "$label ASSAY_COSIGN refused for an unrelated reason ($version)"
      test ! -s "$case_dir/curl.log" || fail "$label ASSAY_COSIGN reached curl ($version)"
      test ! -s "$case_dir/gh.log" || fail "$label ASSAY_COSIGN reached gh ($version)"
      if find "$case_dir/tmp" -mindepth 1 -print -quit | grep -q .; then
        fail "$label ASSAY_COSIGN left installer scratch residue ($version)"
      fi
    done
  done
}

assert_invalid_tag_digest_refuses() {
  local case_dir
  case_dir="$(new_case strict-invalid-tag-digest)"
  if run_installer "$case_dir" ASSAY_REQUIRE_PROVENANCE=1 GH_TAG_MODE=invalid-digest > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    fail 'strict mode installed with an invalid tag object digest'
  fi
  assert_old_binary "$case_dir"
  if grep -F 'attestation verify' "$case_dir/gh.log" >/dev/null; then
    fail 'invalid tag object digest reached attestation verification'
  fi
}

# --- Live transport: the real curl against a local HTTP server ---
#
# The stubs above model curl; these cases run it. On 2026-12-01 three CI installs of v8.0.2
# failed with curl exit 63 ("Maximum file size exceeded") on the 111-byte checksum sidecar: the
# release asset host answered an error whose page was larger than the cap, and curl applies
# --max-filesize to the declared length before -f judges the status. Only the real curl shows
# that ordering, so the server below answers the way GitHub does (a 302 from the release URL to
# the asset host, then the asset or an error page) and a shim rewrites only the host.

SERVER_PID=""
REAL_CURL=""

write_release_server() {
  cat > "$TEST_TMP/release-server.py" <<'PY'
import http.server
import json
import socket
import struct
import sys
import threading
from pathlib import Path

root, plan_path, log_path, port_path = map(Path, sys.argv[1:5])
plan = json.loads(plan_path.read_text(encoding="utf-8"))
served = {}
lock = threading.Lock()
RELEASE_PREFIX = "/gh/Rul1an/assay/releases/download/"


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        # curl stopping a capped transfer, or a scripted reset, ends the socket early.
        pass


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def reply(self, status, body, headers=()):
        self.send_response(status)
        for key, value in headers:
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.startswith(RELEASE_PREFIX):
            # GitHub redirects to a different host, so the asset never arrives on a reused
            # connection; closing this one keeps curl from silently resending a reset request.
            name = self.path.rsplit("/", 1)[-1]
            self.reply(302, b"", [("Location", "/assets/" + name), ("Connection", "close")])
            return
        name = self.path[len("/assets/"):] if self.path.startswith("/assets/") else ""
        if not name or "/" in name or name.startswith("."):
            self.reply(400, b"unexpected path")
            return
        with lock:
            steps = plan.get(name) or [{"status": 200}]
            index = served.get(name, 0)
            served[name] = index + 1
            step = steps[min(index, len(steps) - 1)]
            with log_path.open("a", encoding="utf-8") as log:
                log.write(f"{name} {json.dumps(step, sort_keys=True)}\n")
        if step.get("reset"):
            self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            self.close_connection = True
            self.connection.close()
            return
        status = step.get("status", 200)
        if "body_bytes" in step:
            body = b"x" * step["body_bytes"]
        elif status == 200:
            body = (root / name).read_bytes()
        else:
            body = b"Not Found"
        self.reply(status, body)


server = Server(("127.0.0.1", 0), Handler)
staged = port_path.with_suffix(".staged")
staged.write_text(str(server.server_address[1]), encoding="utf-8")
staged.rename(port_path)
server.serve_forever()
PY
}

make_curl_shim() {
  local bin_dir="$1"
  rm -f "$bin_dir/curl"
  cat > "$bin_dir/curl" <<'EOF'
#!/bin/sh
# Send the installer's release requests to the local server. Every other argument reaches the
# real curl exactly as the installer wrote it.
for arg do
  case "$arg" in
    https://github.com/*)
      printf '%s\n' "$arg" >> "$CURL_LOG"
      arg="http://127.0.0.1:${RELEASE_SERVER_PORT:?}/gh/${arg#https://github.com/}"
      ;;
    http://*|https://*)
      echo "curl shim: unexpected URL $arg" >&2
      exit 2
      ;;
  esac
  set -- "$@" "$arg"
  shift
done
exec "${REAL_CURL:?}" "$@"
EOF
  chmod +x "$bin_dir/curl"
}

start_release_server() {
  local case_dir="$1"
  local plan="$2"
  printf '%s\n' "$plan" > "$case_dir/server-plan.json"
  : > "$case_dir/server.log"
  python3 -I "$TEST_TMP/release-server.py" "$TEST_TMP" "$case_dir/server-plan.json" \
    "$case_dir/server.log" "$case_dir/server.port" 2> "$case_dir/server.err" &
  SERVER_PID=$!
  local _
  for _ in $(seq 1 200); do
    if [ -s "$case_dir/server.port" ]; then
      return 0
    fi
    sleep 0.05
  done
  cat "$case_dir/server.err" >&2
  fail "local release server did not start for $(basename "$case_dir")"
}

stop_release_server() {
  if [ -n "$SERVER_PID" ]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
    SERVER_PID=""
  fi
}

run_live_installer() {
  local case_dir="$1"
  shift
  env -u ASSAY_COSIGN -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY \
    -u ALL_PROXY -u all_proxy -u NO_PROXY -u no_proxy -u CURL_HOME \
    HOME="$case_dir/home" \
    PATH="$case_dir/bin:/usr/bin:/bin" \
    ASSAY_VERSION=5.5.2 \
    ASSAY_INSTALL_DIR="$case_dir/install" \
    CURL_LOG="$case_dir/curl.log" \
    SLEEP_LOG="$case_dir/sleep.log" \
    GH_LOG="$case_dir/gh.log" \
    REAL_CURL="$REAL_CURL" \
    RELEASE_SERVER_PORT="$(cat "$case_dir/server.port")" \
    "$@" \
    sh "$INSTALLER"
}

# How many times the server answered a request for asset $2.
served_count() {
  awk -v name="$2" '$1 == name { count++ } END { print count + 0 }' "$1/server.log"
}

new_live_case() {
  local case_dir
  case_dir="$(new_case "$1")"
  make_curl_shim "$case_dir/bin"
  printf '%s\n' "$case_dir"
}

dump_case() {
  local case_dir="$1"
  echo "--- $(basename "$case_dir") stdout ---" >&2
  cat "$case_dir/stdout" >&2 || true
  echo "--- $(basename "$case_dir") stderr ---" >&2
  cat "$case_dir/stderr" >&2 || true
  echo "--- $(basename "$case_dir") served ---" >&2
  cat "$case_dir/server.log" >&2 || true
}

LIVE_ARCHIVE=assay-v5.5.2-x86_64-unknown-linux-gnu.tar.gz
LIVE_SIDECAR=assay-v5.5.2-x86_64-unknown-linux-gnu.tar.gz.sha256

# What the CI runners met: an error page larger than the sidecar cap, then the asset.
assert_live_transient_error_is_retried() {
  local case_dir
  case_dir="$(new_live_case live-transient-oversized-error)"
  start_release_server "$case_dir" \
    "{\"$LIVE_SIDECAR\": [{\"status\": 503, \"body_bytes\": 512}, {\"status\": 502, \"body_bytes\": 512}, {\"status\": 200}]}"
  if ! run_live_installer "$case_dir" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    stop_release_server
    dump_case "$case_dir"
    fail 'live: a transient HTTP 503 on the checksum sidecar was not retried to success'
  fi
  stop_release_server
  grep -F 'assay 5.5.2 fixture' "$case_dir/install/assay" >/dev/null || \
    fail 'live: install after a retried sidecar did not activate the fixture'
  test "$(served_count "$case_dir" "$LIVE_SIDECAR")" -eq 3 || \
    { dump_case "$case_dir"; fail 'live: retried sidecar was not asked for exactly three times'; }
  grep -F 'HTTP 503, curl exit 63' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the retry warning did not name HTTP 503 behind the curl exit 63'; }
  grep -F 'HTTP 502, curl exit 63' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the second retry warning did not name HTTP 502'; }
  test "$(cat "$case_dir/sleep.log")" = "$(printf '2\n4')" || \
    { dump_case "$case_dir"; fail "live: backoff between attempts was '$(cat "$case_dir/sleep.log")', expected 2 then 4 seconds"; }
}

# The same failure persisting: bounded, and the status reaches the message.
assert_live_persistent_error_reports_status() {
  local case_dir
  case_dir="$(new_live_case live-persistent-oversized-error)"
  start_release_server "$case_dir" "{\"$LIVE_SIDECAR\": [{\"status\": 503, \"body_bytes\": 512}]}"
  if run_live_installer "$case_dir" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    stop_release_server
    fail 'live: a sidecar that only ever answered HTTP 503 was installed'
  fi
  stop_release_server
  assert_old_binary "$case_dir"
  grep -F 'Download failed: HTTP 503, curl exit 63' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the final download failure did not report HTTP 503'; }
  grep -F '(attempt 4 of 4)' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the final download failure did not say the attempts were used up'; }
  test "$(served_count "$case_dir" "$LIVE_SIDECAR")" -eq 4 || \
    { dump_case "$case_dir"; fail 'live: a persistent HTTP 503 was not asked for exactly four times'; }
  test "$(cat "$case_dir/sleep.log")" = "$(printf '2\n4\n8')" || \
    { dump_case "$case_dir"; fail "live: backoff was '$(cat "$case_dir/sleep.log")', expected 2, 4, 8 seconds"; }
}

# A missing asset is an answer, not a blip.
assert_live_not_found_is_not_retried() {
  local case_dir
  case_dir="$(new_live_case live-not-found)"
  start_release_server "$case_dir" "{\"$LIVE_SIDECAR\": [{\"status\": 404}]}"
  if run_live_installer "$case_dir" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    stop_release_server
    fail 'live: a sidecar answered with HTTP 404 was installed'
  fi
  stop_release_server
  assert_old_binary "$case_dir"
  test "$(served_count "$case_dir" "$LIVE_SIDECAR")" -eq 1 || \
    { dump_case "$case_dir"; fail 'live: an HTTP 404 sidecar was asked for more than once'; }
  test ! -s "$case_dir/sleep.log" || \
    { dump_case "$case_dir"; fail 'live: an HTTP 404 sidecar was waited on as if transient'; }
  grep -F 'Download failed: HTTP 404, curl exit 22' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the HTTP 404 sidecar failure did not report its status'; }
}

# A 200 one byte over the cap stops at the cap, inside curl, and is not retried. The exact
# 111-byte sidecar every other case installs is the other side of that boundary.
assert_live_oversized_asset_is_refused_at_the_cap() {
  local case_dir
  case_dir="$(new_live_case live-oversized-ok)"
  start_release_server "$case_dir" "{\"$LIVE_SIDECAR\": [{\"status\": 200, \"body_bytes\": 112}]}"
  if run_live_installer "$case_dir" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    stop_release_server
    fail 'live: a 112-byte sidecar was installed past its 111-byte cap'
  fi
  stop_release_server
  assert_old_binary "$case_dir"
  grep -F 'Download failed: HTTP 200, curl exit 63, response over the 111-byte limit' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the oversized sidecar was not stopped by curl at the 111-byte cap'; }
  test "$(served_count "$case_dir" "$LIVE_SIDECAR")" -eq 1 || \
    { dump_case "$case_dir"; fail 'live: an oversized sidecar was asked for more than once'; }
}

# A connection cut before any response is transient; so is a rate limit on the archive.
assert_live_reset_and_rate_limit_are_retried() {
  local case_dir
  case_dir="$(new_live_case live-reset-and-rate-limit)"
  start_release_server "$case_dir" \
    "{\"$LIVE_ARCHIVE\": [{\"status\": 429, \"body_bytes\": 64}, {\"status\": 200}], \"$LIVE_SIDECAR\": [{\"reset\": true}, {\"status\": 200}]}"
  if ! run_live_installer "$case_dir" > "$case_dir/stdout" 2> "$case_dir/stderr"; then
    stop_release_server
    dump_case "$case_dir"
    fail 'live: a rate-limited archive and a reset sidecar were not retried to success'
  fi
  stop_release_server
  grep -F 'assay 5.5.2 fixture' "$case_dir/install/assay" >/dev/null || \
    fail 'live: install after a reset and a rate limit did not activate the fixture'
  test "$(served_count "$case_dir" "$LIVE_ARCHIVE")" -eq 2 || \
    { dump_case "$case_dir"; fail 'live: a rate-limited archive was not asked for exactly twice'; }
  test "$(served_count "$case_dir" "$LIVE_SIDECAR")" -eq 2 || \
    { dump_case "$case_dir"; fail 'live: a reset sidecar was not asked for exactly twice'; }
  grep -F 'HTTP 429, curl exit 22' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the rate-limit retry did not name HTTP 429'; }
  # The reset follows GitHub's 302, so the last status curl saw is the redirect's.
  grep -F 'no HTTP response after an HTTP 302 redirect, curl exit' "$case_dir/stdout" >/dev/null || \
    { dump_case "$case_dir"; fail 'live: the reset retry did not say no HTTP response arrived'; }
}

run_live_transport_cases() {
  REAL_CURL="$(command -v curl)" || fail 'live transport cases need curl'
  write_release_server
  assert_live_transient_error_is_retried
  assert_live_persistent_error_reports_status
  assert_live_not_found_is_not_retried
  assert_live_oversized_asset_is_refused_at_the_cap
  assert_live_reset_and_rate_limit_are_retried
}

main() {
  TEST_TMP="$(mktemp -d)"
  trap 'stop_release_server; rm -rf "$TEST_TMP"' EXIT
  if [ "$MODE" = "--live-only" ]; then
    make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu
    run_live_transport_cases
    echo 'install release verification: PASS (live transport cases only)'
    return 0
  fi
  assert_precommit_wiring
  make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu
  make_fixture "$TEST_TMP" x86_64-apple-darwin
  make_zip_fixture "$TEST_TMP"
  write_signed_manifest_fixture "$TEST_TMP"
  local extra_version
  for extra_version in v6.6.0 v6.6.1 v6.6.2 v6.6.10 v6.7.0 v6.10.0 v7.0.0 v10.0.0; do
    make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu "$extra_version"
    write_signed_manifest_fixture "$TEST_TMP" "$extra_version"
  done
  make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu v8.1.0 server
  make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu v6.9.0 no-server
  make_fixture "$TEST_TMP" x86_64-unknown-linux-gnu v6.8.9 no-server

  assert_default_success Linux linux
  assert_default_success Darwin macos
  assert_windows_extracts_with_powershell powershell.exe
  assert_windows_extracts_with_powershell pwsh.exe
  assert_windows_without_powershell_refuses
  assert_windows_extraction_failure_refuses
  assert_signed_manifest_success
  assert_signed_manifest_success 6.6.2
  assert_signed_manifest_refusal_preserves_binary fail
  assert_signed_manifest_refusal_preserves_binary missing-bundle
  assert_signed_manifest_refusal_preserves_binary fail 6.6.2
  assert_unavailable_manifest_continues
  assert_unavailable_manifest_continues 6.6.0
  assert_unavailable_manifest_continues 6.6.1
  assert_required_manifest_fetch_refuses 6.6.2 missing-manifest
  assert_required_manifest_fetch_refuses 6.6.2 network-failure
  assert_required_manifest_fetch_refuses 6.6.10 missing-manifest
  assert_required_manifest_fetch_refuses 6.7.0 missing-manifest
  assert_required_manifest_fetch_refuses 6.10.0 missing-manifest
  assert_required_manifest_fetch_refuses 7.0.0 missing-manifest
  assert_required_manifest_fetch_refuses 10.0.0 missing-manifest
  assert_manifest_over_cap_is_refused
  assert_malformed_version_refuses_before_network '6.6.2-rc.1' prerelease
  assert_malformed_version_refuses_before_network 'v6.6' two-part
  assert_malformed_version_refuses_before_network 'not-a-version' garbage
  assert_invalid_cosign_override_refuses_before_network
  for mode in mismatch missing-sidecar malformed-sidecar wrong-asset-sidecar trailing-garbage oversized-sidecar; do
    assert_checksum_failure_preserves_binary "$mode"
  done
  assert_invalid_provenance_mode_refuses_before_network 0 zero
  assert_invalid_provenance_mode_refuses_before_network '' empty
  assert_invalid_provenance_mode_refuses_before_network yes yes
  assert_missing_verifier_refuses
  assert_strict_success
  assert_extra_attestation_invocation_is_rejected \
    "$TEST_TMP/strict-success/gh.log" \
    "$TEST_TMP/strict-success/gh-extra.log"
  assert_strict_failure_preserves_binary
  assert_invalid_tag_digest_refuses
  assert_signal_stops_before_next_network_step HUP 129 hup
  assert_signal_stops_before_next_network_step INT 130 int
  assert_signal_stops_before_next_network_step TERM 143 term
  assert_signal_stops_before_next_network_step \
    TERM 143 term-relative relative after-directory-change
  assert_activation_failure_preserves_binary
  assert_server_installed_beside_assay
  assert_missing_packed_server_is_refused
  assert_unpacked_server_is_reported_not_installed 6.8.9
  assert_unpacked_server_is_reported_not_installed 5.5.2
  assert_server_preparation_failure_preserves_both
  assert_relative_install_dir_resolves_from_invocation_directory
  assert_relative_tmpdir_cleans_after_success
  run_live_transport_cases

  echo 'install release verification: PASS'
}

assert_single_version_policy_function() {
  grep -qE '^signed_checksum_manifest_is_required[[:space:]]*\(\)' "$INSTALLER" || \
    fail 'install.sh does not define signed_checksum_manifest_is_required()'
  local defs
  defs="$(grep -cE '^signed_checksum_manifest_is_required[[:space:]]*\(\)' "$INSTALLER")"
  test "$defs" -eq 1 || fail "expected exactly one version-policy function, found $defs"
}

apply_unconditional_fallback_mutation() {
  local dest="$1"
  python3 - "$INSTALLER" "$dest" <<'PY'
import pathlib
import sys

src, dest = map(pathlib.Path, sys.argv[1:])
text = src.read_text(encoding="utf-8")
old = """    _manifest_required=0
    if signed_checksum_manifest_is_required "$VERSION"; then
        _manifest_required=1
    fi

    if ! download_optional "$_manifest_url" "$_manifest_path" 65536; then
        if [ "$_manifest_required" -eq 1 ]; then
            log_error "signed checksum verification refused: checksums.txt could not be fetched for $VERSION ($DOWNLOAD_FAILURE)."
        fi
        log_warn "verification=signed_manifest_unavailable reason=checksums.txt_not_published"
        return 0
    fi
"""
new = """    if ! download_optional "$_manifest_url" "$_manifest_path" 65536; then
        log_warn "verification=signed_manifest_unavailable reason=checksums.txt_not_published"
        return 0
    fi
"""
if text.count(old) != 1:
    raise SystemExit(f"unconditional-fallback mutation anchor matched {text.count(old)} times")
dest.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
}

if [ "$MODE" = "--no-mutations" ] || [ "$MODE" = "--live-only" ]; then
  main
  exit 0
fi

main
assert_single_version_policy_function

MUTATION_DIR="$(mktemp -d)"
trap 'rm -rf "$TEST_TMP" "$MUTATION_DIR"' EXIT
MUTANT="$MUTATION_DIR/install-unconditional-fallback.sh"
apply_unconditional_fallback_mutation "$MUTANT"
if INSTALLER="$MUTANT" bash "$0" --no-mutations >/dev/null 2>"$MUTATION_DIR/mutant.err"; then
  fail 'named mutation unconditional-fallback stayed green'
fi
if ! grep -F 'v6.6.2 missing-manifest unexpectedly installed without checksums.txt' \
  "$MUTATION_DIR/mutant.err" >/dev/null; then
  cat "$MUTATION_DIR/mutant.err" >&2
  fail 'named mutation unconditional-fallback did not revive the v6.6.2 missing-manifest install'
fi

echo 'install release verification: PASS (unconditional-fallback mutation bites)'

MUTANT="$MUTATION_DIR/install-missing-explicit-cosign-guard.sh"
python3 - "$INSTALLER" "$MUTANT" <<'PYMUT'
import pathlib
import sys

src, dest = map(pathlib.Path, sys.argv[1:])
text = src.read_text(encoding="utf-8")
old = """    if [ "${ASSAY_COSIGN+x}" = x ] && ! cosign_is_present; then
        log_error "ASSAY_COSIGN must name an available executable file: $COSIGN"
    fi
"""
if text.count(old) != 1:
    raise SystemExit(f"explicit-cosign mutation anchor matched {text.count(old)} times")
dest.write_text(text.replace(old, "", 1), encoding="utf-8")
PYMUT
if INSTALLER="$MUTANT" bash "$0" --no-mutations >"$MUTATION_DIR/cosign.out" 2>"$MUTATION_DIR/cosign.err"; then
  fail 'named mutation missing-explicit-cosign-guard stayed green'
fi
if ! grep -F 'missing ASSAY_COSIGN unexpectedly installed (5.5.2)' "$MUTATION_DIR/cosign.err" >/dev/null; then
  cat "$MUTATION_DIR/cosign.err" >&2
  fail 'named mutation missing-explicit-cosign-guard failed for an unrelated reason'
fi
echo 'install release verification: PASS (missing-explicit-cosign-guard mutation bites)'

# Named download mutations. Each rewrites one line of the installer, runs the suite (or only the
# live transport cases) against it, and requires the failure to come from the named assertion.
run_named_mutation() {
  local name="$1"
  local mode="$2"
  local expected="$3"
  local old="$4"
  local new="$5"
  local mutant="$MUTATION_DIR/install-$name.sh"
  python3 - "$INSTALLER" "$mutant" "$name" "$old" "$new" <<'PYMUT'
import pathlib
import sys

src, dest, name, old, new = sys.argv[1:]
text = pathlib.Path(src).read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"{name} mutation anchor matched {text.count(old)} times")
pathlib.Path(dest).write_text(text.replace(old, new, 1), encoding="utf-8")
PYMUT
  if INSTALLER="$mutant" bash "$0" "$mode" >"$MUTATION_DIR/$name$mode.out" 2>"$MUTATION_DIR/$name$mode.err"; then
    fail "named mutation $name stayed green ($mode)"
  fi
  if ! grep -F "FAIL: $expected" "$MUTATION_DIR/$name$mode.err" >/dev/null; then
    cat "$MUTATION_DIR/$name$mode.err" >&2
    fail "named mutation $name failed for an unrelated reason ($mode)"
  fi
  echo "install release verification: PASS ($name mutation bites $mode: $expected)"
}

run_named_mutation retry-removed --live-only \
  'live: a transient HTTP 503 on the checksum sidecar was not retried to success' \
  '        if [ "$_fetch_attempt" -ge "$DOWNLOAD_ATTEMPTS" ] || ! download_failure_is_transient "$_fetch_status" "$_fetch_exit"; then' \
  '        if :; then'
run_named_mutation retry-removed --no-mutations \
  'required manifest fetch (v6.6.2 network-failure) asked for checksums.txt 1 times, expected 4' \
  '        if [ "$_fetch_attempt" -ge "$DOWNLOAD_ATTEMPTS" ] || ! download_failure_is_transient "$_fetch_status" "$_fetch_exit"; then' \
  '        if :; then'
run_named_mutation not-found-retried --live-only \
  'live: an HTTP 404 sidecar was asked for more than once' \
  '        4[0-9][0-9]) return 1 ;;' \
  '        4[0-9][0-9]) return 0 ;;'
run_named_mutation not-found-retried --no-mutations \
  'required manifest fetch (v6.6.2 missing-manifest) asked for checksums.txt 4 times, expected 1' \
  '        4[0-9][0-9]) return 1 ;;' \
  '        4[0-9][0-9]) return 0 ;;'
run_named_mutation status-not-reported --live-only \
  'live: the retry warning did not name HTTP 503 behind the curl exit 63' \
  '            DOWNLOAD_FAILURE="HTTP $_fetch_status"' \
  '            DOWNLOAD_FAILURE="download error"'
run_named_mutation status-not-reported --no-mutations \
  "required manifest fetch (v6.6.2 missing-manifest) refusal did not report 'HTTP 404, curl exit 22'" \
  '            DOWNLOAD_FAILURE="HTTP $_fetch_status"' \
  '            DOWNLOAD_FAILURE="download error"'
run_named_mutation cap-loosened --live-only \
  'live: the oversized sidecar was not stopped by curl at the 111-byte cap' \
  'curl -fsSL --max-filesize "$_fetch_limit" ' \
  'curl -fsSL --max-filesize "$((_fetch_limit + 1))" '
run_named_mutation cap-loosened --no-mutations \
  'sidecar download did not apply its exact pre-materialization byte ceiling' \
  'curl -fsSL --max-filesize "$_fetch_limit" ' \
  'curl -fsSL --max-filesize "$((_fetch_limit + 1))" '
run_named_mutation size-check-removed --no-mutations \
  'manifest over its cap (undeclared length) was accepted and installed' \
  '            if [ "$_fetch_bytes" -le "$_fetch_limit" ]; then' \
  '            if :; then'

# The server threshold, from both sides, and the cleanup of a server candidate. v6.9.0 is the
# first tag that packs assay-mcp-server; v6.8.9 is the last that does not.
run_named_mutation windows-unzip-restored --no-mutations \
  'windows install without unzip failed (powershell.exe)' \
  '        if command -v powershell.exe >/dev/null 2>&1; then
            POWERSHELL=powershell.exe' \
  '        if command -v unzip >/dev/null 2>&1; then unzip -q "$ARCHIVE_NAME"; POWERSHELL=:
        elif command -v powershell.exe >/dev/null 2>&1; then
            POWERSHELL=powershell.exe'
run_named_mutation windows-pwsh-fallback-removed --no-mutations \
  'windows install without unzip failed (pwsh.exe)' \
  '        elif command -v pwsh.exe >/dev/null 2>&1; then' \
  '        elif false; then'
run_named_mutation windows-extraction-failure-unreported --no-mutations \
  'windows extraction failure did not name the archive' \
  '            || log_error "PowerShell could not extract $ARCHIVE_NAME."' \
  '            || exit 1'

run_named_mutation server-threshold-raised --no-mutations \
  'v6.9.0 archive without assay-mcp-server was installed' \
  '    [ "$_min" -ge 9 ]' \
  '    [ "$_min" -ge 10 ]'
run_named_mutation server-threshold-lowered --no-mutations \
  'v6.8.9 install without a packed server failed' \
  '    [ "$_min" -ge 9 ]' \
  '    [ "$_min" -ge 8 ]'
run_named_mutation server-candidate-not-cleaned --no-mutations \
  'failed server preparation left a same-directory candidate behind' \
  '            rm -f "$SERVER_CANDIDATE"' \
  '            :'
