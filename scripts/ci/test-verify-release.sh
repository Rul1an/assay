#!/usr/bin/env bash
# Offline contract tests for verify-release.sh. The live v5.3.0 replay is opt-in:
# bash scripts/ci/verify-release.sh --self-test
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ORACLE="${ROOT}/scripts/ci/verify-release.sh"
ASSET_CONTRACT="${ROOT}/scripts/ci/release_asset_contract.sh"
RELEASE_TAG_READER="${ROOT}/scripts/ci/read-assay-release-tag.sh"
PROCESS_GROUP_LIB="${ROOT}/scripts/ci/lib/process_group.py"

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}

expect_status() {
  local expected="$1"
  shift
  local status=0
  "$@" >/dev/null 2>&1 || status=$?
  [[ "$status" -eq "$expected" ]] || fail "expected exit $expected, got $status: $*"
}

# A copied oracle loads lib/process_group.py beside itself; without it a mutant
# fails on the missing module instead of on its mutation.
copy_oracle_lib() {
  mkdir -p "$1/lib"
  cp "$PROCESS_GROUP_LIB" "$1/lib/"
}

[[ -f "$ORACLE" ]] || fail "release oracle is missing: $ORACLE"
[[ -f "$ASSET_CONTRACT" ]] || fail "shared release asset contract is missing: $ASSET_CONTRACT"
[[ -f "$RELEASE_TAG_READER" ]] || fail "release tag reader is missing: $RELEASE_TAG_READER"
[[ -f "$PROCESS_GROUP_LIB" ]] || fail "process-group rule is missing: $PROCESS_GROUP_LIB"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

release_tag="$(bash "$RELEASE_TAG_READER")"

candidate_paths=(
  Cargo.toml .github/assay-release-tag README.md docs/index.md
  docs/getting-started/index.md docs/getting-started/installation.md
  docs/getting-started/quickstart.md docs/getting-started/ci-integration.md
  docs/reference/cli/index.md docs/reference/release.md docs/AIcontext/user-flows.md docs/use-cases/ci-gate.md
)

make_candidate() {
  local destination="$1" version="$2"
  local path
  for path in "${candidate_paths[@]}"; do
    mkdir -p "$destination/$(dirname "$path")"
    cp "$ROOT/$path" "$destination/$path"
  done
  python3 - "$destination/Cargo.toml" "$version" <<'PY'
import pathlib
import re
import sys

path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
section = re.search(r"(?ms)^\[workspace\.package\]$(.*?)(?=^\[|\Z)", text)
if not section:
    raise SystemExit("workspace.package section is missing")
replacement = re.sub(
    r'^version\s*=\s*"[^"]+"\s*$',
    f'version = "{sys.argv[2]}"',
    section.group(1),
    count=1,
    flags=re.M,
)
if not re.search(r'^version\s*=\s*"[^"]+"\s*$', section.group(1), re.M):
    raise SystemExit("workspace.package version is missing")
path.write_text(text[: section.start(1)] + replacement + text[section.end(1) :], encoding="utf-8")
PY
}

fixture_gh="$tmp/fixture-gh"
cat >"$fixture_gh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
[[ "${1:-}" == api && "${2:-}" =~ ^repos/Rul1an/assay/contents/(.*)\?ref=([0-9a-f]{40})$ ]] \
  || exit 64
path="${BASH_REMATCH[1]}"
[[ "${BASH_REMATCH[2]}" == "${PIN_SHA:-}" ]] || exit 65
python3 - "$FIXTURE_ROOT/$path" <<'PY'
import base64
import json
import pathlib
import sys

print(json.dumps({"content": base64.b64encode(pathlib.Path(sys.argv[1]).read_bytes()).decode()}))
PY
SH
chmod +x "$fixture_gh"

# Candidate source version and last-published install truth are independent.
# A release-prep tree may lead the install pin until the new release exists.
current_candidate="$tmp/current-candidate"
make_candidate "$current_candidate" 5.4.0
expect_status 0 env FIXTURE_ROOT="$current_candidate" GH="$fixture_gh" \
  VERSION=5.4.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" "$ORACLE" --pre-tag

next_candidate="$tmp/next-candidate"
make_candidate "$next_candidate" 5.5.0
expect_status 0 env FIXTURE_ROOT="$next_candidate" GH="$fixture_gh" \
  VERSION=5.5.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" "$ORACLE" --pre-tag

# Historical tags used the old label. The same text is stale in an 8.x tree.
for version in 7.0.3 8.0.0; do
  legacy="$tmp/legacy-label-$version"
  make_candidate "$legacy" "$version"
  for doc in README.md docs/index.md; do
    sed 's/^Install pin:/Current release:/' "$legacy/$doc" > "$legacy/$doc.tmp"
    mv "$legacy/$doc.tmp" "$legacy/$doc"
  done
  expected=1
  if [[ "$version" == 7.0.3 ]]; then expected=0; fi
  expect_status "$expected" env FIXTURE_ROOT="$legacy" GH="$fixture_gh" \
    VERSION="$version" PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" "$ORACLE" --pre-tag
done

drift_candidate="$tmp/drift-candidate"
cp -R "$current_candidate" "$drift_candidate"
printf 'v5.3.0\n' >"$drift_candidate/.github/assay-release-tag"
expect_status 1 env FIXTURE_ROOT="$drift_candidate" GH="$fixture_gh" \
  VERSION=5.4.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" "$ORACLE" --pre-tag

malformed_candidate="$tmp/malformed-candidate"
cp -R "$current_candidate" "$malformed_candidate"
printf 'latest\n' >"$malformed_candidate/.github/assay-release-tag"
expect_status 1 env FIXTURE_ROOT="$malformed_candidate" GH="$fixture_gh" \
  VERSION=5.4.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" "$ORACLE" --pre-tag

# Mutation proof: restoring the old release-specific literal must fail on the
# current candidate instead of turning the next release into another edit site.
pin_mutant_dir="$tmp/pin-mutant"
mkdir -p "$pin_mutant_dir"
cp "$ORACLE" "$ASSET_CONTRACT" "$RELEASE_TAG_READER" "$pin_mutant_dir/"
copy_oracle_lib "$pin_mutant_dir"
python3 - "$pin_mutant_dir/verify-release.sh" <<'PY'
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
dynamic_pin = 'pin = f"cargo install assay-cli --version {published_version} --locked"'
dynamic_link = 'link = f"Install pin: [`{published_tag}`](https://github.com/Rul1an/assay/releases/tag/{published_tag})"'
if text.count(dynamic_pin) != 1 or text.count(dynamic_link) != 1:
    raise SystemExit("published release derivation anchors moved")
text = text.replace(dynamic_pin, 'pin = "cargo install assay-cli --version 5.3.0 --locked"', 1)
text = text.replace(
    dynamic_link,
    'link = "Install pin: [`v5.3.0`](https://github.com/Rul1an/assay/releases/tag/v5.3.0)"',
    1,
)
path.write_text(text, encoding="utf-8")
PY
expect_status 1 env FIXTURE_ROOT="$current_candidate" GH="$fixture_gh" \
  VERSION=5.4.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" \
  "$pin_mutant_dir/verify-release.sh" --pre-tag

# Mutation proof: the source fetch must stay bound to the requested candidate
# commit, not merely to the expected repository path.
ref_mutant_dir="$tmp/ref-mutant"
mkdir -p "$ref_mutant_dir"
cp "$ORACLE" "$ASSET_CONTRACT" "$RELEASE_TAG_READER" "$ref_mutant_dir/"
copy_oracle_lib "$ref_mutant_dir"
python3 - "$ref_mutant_dir/verify-release.sh" <<'PY'
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
anchor = 'repos/$REPO/contents/$path?ref=$sha'
if text.count(anchor) != 1:
    raise SystemExit("candidate source ref anchor moved")
text = text.replace(anchor, f"repos/$REPO/contents/$path?ref={'0' * 40}", 1)
path.write_text(text, encoding="utf-8")
PY
expect_status 2 env FIXTURE_ROOT="$current_candidate" GH="$fixture_gh" \
  VERSION=5.4.0 PIN_SHA="$(git -C "$ROOT" rev-parse HEAD)" \
  "$ref_mutant_dir/verify-release.sh" --pre-tag

expected_assets="$("$ORACLE" --unit-expected-assets 5.3.0)"
[[ "$(printf '%s\n' "$expected_assets" | wc -l | tr -d ' ')" -eq 26 ]] \
  || fail "asset generator did not produce 26 names"
printf '%s\n' "$expected_assets" | grep -qxF 'assay-v5.3.0-release-proof-kit.tar.gz' \
  || fail "asset generator omitted proof kit"
printf '%s\n' "$expected_assets" | grep -qxF 'assay-mcp-server-v5.3.0-x86_64-unknown-linux-gnu.tar.gz' \
  || fail "asset generator omitted standalone x86_64 MCP server"
printf '%s\n' "$expected_assets" | grep -qxF 'assay-mcp-server-v5.3.0-aarch64-unknown-linux-gnu.tar.gz' \
  || fail "asset generator omitted standalone aarch64 MCP server"
printf '%s\n' "$expected_assets" | grep -qxF 'checksums.txt' \
  || fail "asset generator omitted checksums.txt"
printf '%s\n' "$expected_assets" | grep -qxF 'checksums.txt.sigstore.json' \
  || fail "asset generator omitted checksums.txt.sigstore.json"
printf '%s\n' "$expected_assets" | grep -qxF 'assay-v5.3.0-build-provenance.sigstore.json' \
  || fail "asset generator omitted the build-provenance bundle"
if printf '%s\n' "$expected_assets" | grep -qxF 'latest.json'; then
  fail "asset generator must not accept latest.json"
fi

assert_server_installability() {
  local tag="$1" expected_server="$2" expected_mcp_installability actual_mcp_installability
  expected_mcp_installability=$(cat <<EOF
assay-mcp-server	x86_64-unknown-linux-gnu	${expected_server}	assay-${tag}-x86_64-unknown-linux-gnu.tar.gz
assay-mcp-server	aarch64-unknown-linux-gnu	${expected_server}	assay-${tag}-aarch64-unknown-linux-gnu.tar.gz
assay-mcp-server	x86_64-apple-darwin	${expected_server}	assay-${tag}-x86_64-apple-darwin.tar.gz
assay-mcp-server	aarch64-apple-darwin	${expected_server}	assay-${tag}-aarch64-apple-darwin.tar.gz
assay-mcp-server	x86_64-pc-windows-msvc	${expected_server}	assay-${tag}-x86_64-pc-windows-msvc.zip
EOF
)
  actual_mcp_installability="$($ORACLE --unit-installability-matrix "$tag" | grep '^assay-mcp-server')"
  [[ "$actual_mcp_installability" == "$expected_mcp_installability" ]] \
    || fail "MCP server installability matrix is not the measured release surface"
}
assert_server_installability v8.1.0 manual_step
assert_server_installability v8.1.1 installer
assert_server_installability v9.4.0 installer

release_doc="$ROOT/docs/reference/release.md"
documented_matrix="$(sed -n \
  '/<!-- release-installability-matrix:start -->/,/<!-- release-installability-matrix:end -->/p' \
  "$release_doc" | sed '1d;$d')"
generated_matrix="$($ORACLE --unit-installability-markdown "$release_tag")"
[[ -n "$documented_matrix" && "$documented_matrix" == "$generated_matrix" ]] \
  || fail "release documentation did not come from the installability contract"

# Both release consumers must call the shared contract. Reintroducing a local
# expected_assets function would create a second release truth.
if grep -Eq '^expected_assets\(\)' "$ORACLE"; then
  fail "release verifier carries a local expected_assets implementation"
fi

# Abbreviated identifiers are never resolved or expanded.
expect_status 1 "$ORACLE" --unit-validate-sha bbb5e7fe4
expect_status 1 env PIN_SHA= "$ORACLE" --pre-tag
expect_status 1 env PIN_SHA=bbb5e7fe4 "$ORACLE" --pre-tag

# The proof/provenance pair and their checksums were intentionally unattested in
# v5.3.0. A 404 for only these four names is expected-absent, not a finding.
for name in \
  assay-v5.3.0-release-proof-kit.tar.gz \
  assay-v5.3.0-release-proof-kit.tar.gz.sha256 \
  assay-v5.3.0-release-provenance.json \
  assay-v5.3.0-release-provenance.json.sha256; do
  [[ "$("$ORACLE" --unit-classify-attestation "$name" 404)" == "expected-absent" ]] \
    || fail "expected-absent attestation was not classified green: $name"
done
expect_status 1 "$ORACLE" --unit-classify-attestation assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz 404
for status in 401 403 429 500; do
  expect_status 2 "$ORACLE" --unit-classify-attestation \
    assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$status"
done

# Attestation lookup must use the authenticated GitHub client while preserving
# the HTTP status needed to distinguish expected absence from infrastructure.
attestation_gh="$tmp/attestation-gh"
attestation_gh_log="$tmp/attestation-gh.log"
cat >"$attestation_gh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$FAKE_GH_LOG"
[[ "${1:-}" == api && "${2:-}" == --include ]] || exit 64
shift 2
[[ " $* " == *" -H Accept: application/vnd.github+json "* ]] || exit 65
[[ " $* " == *" -H X-GitHub-Api-Version: 2022-11-28 "* ]] || exit 66
[[ "${*: -1}" == repos/Rul1an/assay/attestations/sha256:* ]] || exit 67
[[ "${FAKE_HTTP_STATUS:-}" != transport ]] || exit 68
if [[ "${FAKE_HTTP_STATUS:-}" == timeout ]]; then
  sleep 30
fi
if [[ "${FAKE_HTTP_STATUS:-}" == oversize ]]; then
  printf 'HTTP/2.0 200 Fixture\r\nContent-Type: application/json\r\n\r\n'
  python3 - <<'PY'
import sys
sys.stdout.write("x" * (1024 * 1024 + 1))
PY
  sleep 30
fi
printf 'HTTP/2.0 %s Fixture\r\nContent-Type: application/json\r\n\r\n' "$FAKE_HTTP_STATUS"
if [[ -v FAKE_HTTP_BODY ]]; then
  printf '%s\n' "$FAKE_HTTP_BODY"
else
  printf '%s\n' '{}'
fi
[[ "$FAKE_HTTP_STATUS" == 200 ]] || exit 1
SH
chmod +x "$attestation_gh"

dummy_digest="sha256:$(printf 'a%.0s' {1..64})"
attestation_response="$tmp/attestation-response.json"
valid_attestation='{"attestations":[{"bundle":{"dsseEnvelope":{"payloadType":"application/vnd.in-toto+json"}}}]}'

expect_status 0 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=200 \
  FAKE_HTTP_BODY="$valid_attestation" GH="$attestation_gh" \
  "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"
[[ "$(cat "$attestation_response")" == "$valid_attestation" ]] \
  || fail "authenticated attestation query did not retain the response body"

expect_status 0 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=404 \
  GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-release-proof-kit.tar.gz "$dummy_digest" "$attestation_response"
expect_status 1 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=404 \
  GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"
for status in 401 403 429; do
  expect_status 2 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS="$status" \
    GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
    assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"
done

attestation_stderr="$tmp/attestation-refusal.stderr"
status=0
env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=403 GH="$attestation_gh" \
  "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response" \
  >/dev/null 2>"$attestation_stderr" || status=$?
[[ "$status" -eq 2 ]] || fail "attestation refusal was not infrastructure (got $status)"
grep -q '^INFRA:' "$attestation_stderr" \
  || fail "attestation refusal diagnostic is not infrastructure"
if grep -q '^FINDING:' "$attestation_stderr"; then
  fail "attestation refusal was mislabeled as a finding"
fi

expect_status 2 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=transport \
  GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"

expect_status 1 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=200 \
  FAKE_HTTP_BODY='{}' GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"

attestation_stderr="$tmp/attestation-timeout.stderr"
status=0
env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=timeout \
  ASSAY_RELEASE_GH_TIMEOUT_SECONDS=0.2 GH="$attestation_gh" \
  "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response" \
  >/dev/null 2>"$attestation_stderr" || status=$?
[[ "$status" -eq 2 ]] || fail "attestation timeout was not infrastructure (got $status)"
grep -q 'deadline' "$attestation_stderr" \
  || fail "attestation timeout diagnostic does not name the deadline"

attestation_stderr="$tmp/attestation-oversize.stderr"
status=0
env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=oversize \
  ASSAY_RELEASE_GH_TIMEOUT_SECONDS=2 GH="$attestation_gh" \
  "$ORACLE" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response" \
  >/dev/null 2>"$attestation_stderr" || status=$?
[[ "$status" -eq 2 ]] || fail "oversize attestation response was not infrastructure (got $status)"
grep -q 'combined stdout+stderr' "$attestation_stderr" \
  || fail "oversize attestation diagnostic does not name the byte ceiling"

grep -Fq 'api --include' "$attestation_gh_log" \
  || fail "attestation lookup did not use authenticated gh api"
if grep -Eqi 'authorization|bearer|token' "$attestation_gh_log"; then
  fail "attestation lookup exposed credential material in process arguments"
fi

# GitHub wraps the in-toto statement in a Sigstore bundle. The required
# application/vnd.in-toto+json value belongs to dsseEnvelope.payloadType.
attestation="$tmp/attestation.json"
mkdir -p "$tmp"
printf '%s\n' \
  '{"attestations":[{"bundle":{"mediaType":"application/vnd.dev.sigstore.bundle.v0.3+json","dsseEnvelope":{"payloadType":"application/vnd.in-toto+json"}}}]}' \
  >"$attestation"
expect_status 0 "$ORACLE" --unit-verify-attestation-json "$attestation"

# Mutation proof: treating expected 404s as failures must make the targeted
# assertion red. This checks behavior through a copied oracle, not a mock.
mutant_dir="$tmp/expected-absent-mutant"
mkdir -p "$mutant_dir"
cp "$ORACLE" "$ASSET_CONTRACT" "$mutant_dir/"
copy_oracle_lib "$mutant_dir"
mutant="$mutant_dir/verify-release.sh"
python3 - "$mutant" <<'PY'
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
needle = 'printf \'%s\\n\' "expected-absent"\n      else'
if needle not in text:
    raise SystemExit("expected-absent implementation anchor moved")
path.write_text(text.replace(needle, 'return 1\n      else', 1), encoding="utf-8")
PY
expect_status 1 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=404 \
  GH="$attestation_gh" "$mutant" --unit-check-attestation \
  assay-v5.3.0-release-proof-kit.tar.gz "$dummy_digest" "$attestation_response"

# Mutation proof: API refusal is infrastructure, never a release finding.
infra_mutant_dir="$tmp/infra-mutant"
mkdir -p "$infra_mutant_dir"
cp "$ORACLE" "$ASSET_CONTRACT" "$infra_mutant_dir/"
copy_oracle_lib "$infra_mutant_dir"
infra_mutant="$infra_mutant_dir/verify-release.sh"
python3 - "$infra_mutant" <<'PY'
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
needle = '    *) return 2 ;;'
if text.count(needle) != 1:
    raise SystemExit("attestation infrastructure classification anchor moved")
path.write_text(text.replace(needle, '    *) return 1 ;;', 1), encoding="utf-8")
PY
expect_status 1 env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=403 \
  GH="$attestation_gh" "$infra_mutant" --unit-check-attestation \
  assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz "$dummy_digest" "$attestation_response"

# A heredoc supplies Python's stdin itself, so piping JSON into one silently
# loses the JSON. Release and provenance JSON must be parsed from a path.
if grep -Eq '\|[[:space:]]*(python3|"\$PYTHON")[[:space:]].*<<' "$ORACLE"; then
  fail "oracle pipes JSON into a Python heredoc"
fi
grep -q 'bounded_capture' "$ORACLE" || fail "oracle has no bounded JSON capture"

# A stalled GitHub CLI must be bounded by the verifier itself. The outer Python
# watchdog protects this test from hanging when that inner deadline regresses.
fake_gh="$tmp/gh"
cat >"$fake_gh" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$$" >"$FAKE_GH_PID_FILE"
# The deadline's TERM can land before an interpreter has started. An ignored
# disposition survives fork and exec, so the descendant resists TERM from its
# first instruction, and the shell records its pid without waiting on Python.
trap '' TERM
python3 - <<'PY' &
import os
import time

os.close(1)
os.close(2)
while True:
    time.sleep(30)
PY
printf '%s\n' "$!" >>"$FAKE_GH_PID_FILE"
trap - TERM
wait
SH
chmod +x "$fake_gh"

status_file="$tmp/hung-gh.status"
stderr_file="$tmp/hung-gh.stderr"
pid_file="$tmp/hung-gh.pid"
survivor_file="$tmp/hung-gh.survivors"
FAKE_GH_PID_FILE="$pid_file" \
ASSAY_RELEASE_GH_TIMEOUT_SECONDS=0.2 \
GH="$fake_gh" \
python3 - "$PROCESS_GROUP_LIB" "$ORACLE" "$status_file" "$stderr_file" "$pid_file" "$survivor_file" <<'PY'
import os
import pathlib
import signal
import subprocess
import sys
import time
from runpy import run_path

signal_process_group = run_path(sys.argv[1])["signal_process_group"]
oracle, status_path, stderr_path, pid_path, survivor_path = sys.argv[2:]
process = subprocess.Popen(
    [oracle, "--self-test"],
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    start_new_session=True,
)
try:
    _, stderr = process.communicate(timeout=2.0)
    status = process.returncode
except subprocess.TimeoutExpired:
    signal_process_group(process.pid, signal.SIGKILL, process)
    try:
        pids = pathlib.Path(pid_path).read_text(encoding="utf-8").splitlines()
        if pids:
            signal_process_group(int(pids[0]), signal.SIGKILL)
    except (FileNotFoundError, ValueError):
        pass
    _, stderr = process.communicate()
    status = 124
pids = []
try:
    pids = [int(pid) for pid in pathlib.Path(pid_path).read_text(encoding="utf-8").splitlines()]
except (FileNotFoundError, ValueError):
    pass
# kill(pid, 0) also succeeds on a zombie, and these orphans are reaped by
# launchd or init, not by us. A pid is gone once ESRCH arrives; one that still
# answers when the drain window closes is a survivor.
deadline = time.monotonic() + 1.0
survivors = []
for pid in pids:
    while True:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            break
        if time.monotonic() >= deadline:
            survivors.append(pid)
            break
        time.sleep(0.01)
pathlib.Path(survivor_path).write_text(
    "".join(f"{pid}\n" for pid in survivors), encoding="utf-8"
)
if pids:
    signal_process_group(pids[0], signal.SIGKILL)
pathlib.Path(status_path).write_text(f"{status}\n", encoding="utf-8")
pathlib.Path(stderr_path).write_bytes(stderr)
PY
[[ "$(cat "$status_file")" -eq 2 ]] \
  || fail "hung gh was not classified as infrastructure exit 2 (got $(cat "$status_file"))"
grep -q 'deadline' "$stderr_file" || fail "hung gh diagnostic does not name the deadline"
[[ -s "$pid_file" ]] || fail "fake gh did not record its pid"
[[ ! -s "$survivor_file" ]] \
  || fail "hung gh processes survived verifier timeout: $(tr '\n' ' ' <"$survivor_file")"
[[ "$(wc -l <"$pid_file" | tr -d ' ')" -eq 2 ]] \
  || fail "fake gh did not record both parent and descendant pids"

# The ceiling applies while reading and across both streams. Each stream stays
# below 1 MiB, then the fake sleeps so a post-completion check loses to timeout.
cap_gh="$tmp/cap-gh"
cat >"$cap_gh" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$$" >"$FAKE_GH_PID_FILE"
exec python3 - <<'PY'
import sys
import time

sys.stdout.buffer.write(b"o" * (600 * 1024))
sys.stdout.buffer.flush()
sys.stderr.buffer.write(b"e" * (600 * 1024))
sys.stderr.buffer.flush()
time.sleep(30)
PY
SH
chmod +x "$cap_gh"

cap_status_file="$tmp/cap-gh.status"
cap_stderr_file="$tmp/cap-gh.stderr"
cap_pid_file="$tmp/cap-gh.pid"
FAKE_GH_PID_FILE="$cap_pid_file" \
ASSAY_RELEASE_GH_TIMEOUT_SECONDS=2 \
GH="$cap_gh" \
python3 - "$PROCESS_GROUP_LIB" "$ORACLE" "$cap_status_file" "$cap_stderr_file" "$cap_pid_file" <<'PY'
import pathlib
import signal
import subprocess
import sys
from runpy import run_path

signal_process_group = run_path(sys.argv[1])["signal_process_group"]
oracle, status_path, stderr_path, pid_path = sys.argv[2:]
process = subprocess.Popen(
    [oracle, "--self-test"],
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    start_new_session=True,
)
try:
    _, stderr = process.communicate(timeout=5.0)
    status = process.returncode
except subprocess.TimeoutExpired:
    signal_process_group(process.pid, signal.SIGKILL, process)
    _, stderr = process.communicate()
    status = 124
pathlib.Path(status_path).write_text(f"{status}\n", encoding="utf-8")
pathlib.Path(stderr_path).write_bytes(stderr)
try:
    fake_pid = int(pathlib.Path(pid_path).read_text(encoding="utf-8").strip())
    signal_process_group(fake_pid, signal.SIGKILL)
except (FileNotFoundError, ValueError):
    pass
PY
[[ "$(cat "$cap_status_file")" -eq 2 ]] \
  || fail "combined output overflow was not infrastructure exit 2 (got $(cat "$cap_status_file"))"
grep -q 'combined stdout+stderr' "$cap_stderr_file" \
  || fail "combined output overflow lacks the size diagnostic"
if grep -q 'deadline' "$cap_stderr_file"; then
  fail "combined output overflow reached the command deadline"
fi
[[ -s "$cap_pid_file" ]] || fail "combined output fake gh did not record its pid"
if kill -0 "$(cat "$cap_pid_file")" 2>/dev/null; then
  fail "combined output fake gh survived the size ceiling"
fi

# Charge before display: the one byte beyond the cap must not reach stderr.
sink_gh="$tmp/sink-gh"
cat >"$sink_gh" <<'SH'
#!/usr/bin/env bash
exec python3 - <<'PY'
import sys
import time

sys.stderr.buffer.write(b"\x01" * (1024 * 1024 + 1))
sys.stderr.buffer.flush()
time.sleep(30)
PY
SH
chmod +x "$sink_gh"

sink_stderr_file="$tmp/sink-gh.stderr"
sink_status=0
ASSAY_RELEASE_GH_TIMEOUT_SECONDS=2 GH="$sink_gh" \
  "$ORACLE" --self-test >/dev/null 2>"$sink_stderr_file" || sink_status=$?
[[ "$sink_status" -eq 2 ]] \
  || fail "stderr overflow was not infrastructure exit 2 (got $sink_status)"
grep -q 'combined stdout+stderr' "$sink_stderr_file" \
  || fail "stderr overflow lacks the size diagnostic"
if grep -q 'deadline' "$sink_stderr_file"; then
  fail "stderr overflow reached the command deadline"
fi
python3 - "$sink_stderr_file" <<'PY'
import pathlib
import sys

visible = pathlib.Path(sys.argv[1]).read_bytes().count(b"\x01")
limit = 1024 * 1024
if visible != limit:
    raise SystemExit(
        f"overflow bytes reached stderr: expected {limit} visible child bytes, got {visible}"
    )
PY

for invalid_timeout in 0 nan invalid; do
  status=0
  diagnostic="$(
    ASSAY_RELEASE_GH_TIMEOUT_SECONDS="$invalid_timeout" GH="$fake_gh" \
      "$ORACLE" --self-test 2>&1 >/dev/null
  )" || status=$?
  [[ "$status" -eq 2 ]] \
    || fail "invalid gh deadline '$invalid_timeout' did not fail as infrastructure"
  printf '%s\n' "$diagnostic" | grep -q 'must be a positive finite number' \
    || fail "invalid gh deadline '$invalid_timeout' lacks a bounded diagnostic"
done

# The release job writes three manifest assets after `actions/attest-build-provenance` has run on
# `release/*`: the copied build-provenance bundle, checksums.txt and its Sigstore bundle. They are not
# subjects of that attestation step, so in the current release producer a 404 for exactly these names
# is expected-absent. Every other
# 404 stays a finding (a near miss or another version's name included), a 200 must still be a valid
# attestation, and refusals stay infrastructure. checksums.txt, its bundle and server.json carry no
# version, so those rows pass the release version explicitly. Every row is collected and the block
# fails once, naming each wrong row.
manifest_wrong_count=0
manifest_wrong_text=""
# A row must reach the classification: a usage refusal is always wrong, even when its exit status
# happens to equal the expected one (usage and infrastructure both exit 2).
manifest_row() {
  local description="$1" want_status="$2" want_out="$3" want_err="$4" status=0 out wrong=""
  local err_file="$tmp/manifest-row.stderr"
  shift 4
  out="$("$@" 2>"$err_file")" || status=$?
  [[ "$status" -eq "$want_status" ]] || wrong+=" exit ${status} (want ${want_status});"
  [[ "$want_out" == - || "$out" == "$want_out" ]] || wrong+=" stdout '${out}' (want '${want_out}');"
  if grep -q 'usage:' "$err_file"; then
    wrong+=" the entry refused its arguments (usage);"
  fi
  if [[ "$want_err" != - ]] && ! grep -Eq "$want_err" "$err_file"; then
    wrong+=" stderr lacks /${want_err}/;"
  fi
  if [[ -n "$wrong" ]]; then
    manifest_wrong_count=$((manifest_wrong_count + 1))
    manifest_wrong_text+="  ${description}:${wrong}"$'\n'
  fi
}
# Name-derived release version where the name carries one; explicit otherwise.
manifest_version_args() {
  if [[ "$1" == *v5.3.0* ]]; then
    return 0
  fi
  printf '%s\n' 5.3.0
}
manifest_names=(assay-v5.3.0-build-provenance.sigstore.json checksums.txt checksums.txt.sigstore.json)

# K7: the three names are exactly the producer contract's manifest assets.
contract_manifest="$(bash -c 'source "$1"; release_manifest_assets v5.3.0' _ "$ASSET_CONTRACT" | LC_ALL=C sort)"
[[ "$contract_manifest" == "$(printf '%s\n' "${manifest_names[@]}" | LC_ALL=C sort)" ]] \
  || fail "manifest asset names differ from release_manifest_assets: $contract_manifest"

for name in "${manifest_names[@]}"; do
  version_args=()
  while IFS= read -r arg; do version_args+=("$arg"); done < <(manifest_version_args "$name")
  # R1/R2: a 404 for a manifest asset is expected-absent, through classification and the lookup.
  manifest_row "R $name classify 404" 0 expected-absent - \
    "$ORACLE" --unit-classify-attestation "$name" 404 ${version_args[@]+"${version_args[@]}"}
  manifest_row "R $name lookup 404" 0 - - env FAKE_GH_LOG="$attestation_gh_log" FAKE_HTTP_STATUS=404 \
    GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
    "$name" "$dummy_digest" "$attestation_response" ${version_args[@]+"${version_args[@]}"}
  # K5: a 200 is still checked as an attestation; a malformed one is a finding.
  manifest_row "K5 $name lookup 200 malformed" 1 - '^FINDING: invalid attestation' env FAKE_GH_LOG="$attestation_gh_log" \
    FAKE_HTTP_STATUS=200 FAKE_HTTP_BODY='{}' GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
    "$name" "$dummy_digest" "$attestation_response" ${version_args[@]+"${version_args[@]}"}
  # K6: refusals and transport failures stay infrastructure.
  for status in 401 403 429 500; do
    manifest_row "K6 $name classify $status" 2 - - \
      "$ORACLE" --unit-classify-attestation "$name" "$status" ${version_args[@]+"${version_args[@]}"}
  done
  manifest_row "K6 $name lookup transport" 2 - '^INFRA: could not query attestation' env FAKE_GH_LOG="$attestation_gh_log" \
    FAKE_HTTP_STATUS=transport GH="$attestation_gh" "$ORACLE" --unit-check-attestation \
    "$name" "$dummy_digest" "$attestation_response" ${version_args[@]+"${version_args[@]}"}
done

# K2: every other contract asset, payloads and their checksums included, is a finding on 404,
# except the four names already expected-absent (K1, checked above).
while IFS= read -r name; do
  case "$name" in
    assay-v5.3.0-build-provenance.sigstore.json|checksums.txt|checksums.txt.sigstore.json) continue ;;
    assay-v5.3.0-release-proof-kit.tar.gz|assay-v5.3.0-release-proof-kit.tar.gz.sha256) continue ;;
    assay-v5.3.0-release-provenance.json|assay-v5.3.0-release-provenance.json.sha256) continue ;;
  esac
  version_args=()
  while IFS= read -r arg; do version_args+=("$arg"); done < <(manifest_version_args "$name")
  manifest_row "K2 $name classify 404" 1 - - \
    "$ORACLE" --unit-classify-attestation "$name" 404 ${version_args[@]+"${version_args[@]}"}
done < <(printf '%s\n' "$expected_assets")

# K3: near misses are not manifest assets.
for name in \
  assay-v5.3.0-build-provenance.sigstore.json.sha256 \
  assay-v5.3.0-build-provenance.json \
  assay-v5.3.0-build-provenance.sigstore.jsonx \
  checksums.txt.sha256 \
  checksums.txt.sig \
  checksums.txt.sigstore.json.bak \
  Checksums.txt; do
  version_args=()
  while IFS= read -r arg; do version_args+=("$arg"); done < <(manifest_version_args "$name")
  manifest_row "K3 $name classify 404" 1 - - \
    "$ORACLE" --unit-classify-attestation "$name" 404 ${version_args[@]+"${version_args[@]}"}
done

# K4: another release's bundle name is a finding for this release.
manifest_row "K4 assay-v9.9.9-build-provenance.sigstore.json as 5.3.0 classify 404" 1 - - \
  "$ORACLE" --unit-classify-attestation assay-v9.9.9-build-provenance.sigstore.json 404 5.3.0

if [[ "$manifest_wrong_count" -ne 0 ]]; then
  printf '%s' "$manifest_wrong_text" >&2
  fail "manifest-asset attestation classification: ${manifest_wrong_count} row(s) wrong"
fi

# The explicit release version is validated by the shared contract; a name without a version still
# needs one.
for args in "checksums.txt 404 not-a-version" "checksums.txt 404" "checksums.txt 404 5.3.0 extra"; do
  status=0
  # shellcheck disable=SC2086 # the argument list is split on purpose
  "$ORACLE" --unit-classify-attestation $args >/dev/null 2>"$tmp/manifest-usage.stderr" || status=$?
  [[ "$status" -eq 2 ]] && grep -q 'usage:' "$tmp/manifest-usage.stderr" \
    || fail "attestation test entry accepted invalid arguments: $args (exit $status)"
done

# Mutation proof on copied oracles: each mutation must flip its own row.
manifest_mutant() {
  local dir="$tmp/manifest-mutant-$1"
  mkdir -p "$dir"
  cp "$ORACLE" "$ASSET_CONTRACT" "$dir/"
  copy_oracle_lib "$dir"
  python3 - "$dir/verify-release.sh" "$2" "$3" <<'PY'
import pathlib
import sys

path, old, new = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"mutation anchor is not unique: {old!r}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  printf '%s\n' "$dir/verify-release.sh"
}
manifest_case='"assay-v${VERSION}-build-provenance.sigstore.json"|checksums.txt|checksums.txt.sigstore.json) return 0 ;;'
# M1: dropping any one manifest name makes its 404 a finding again.
mutant="$(manifest_mutant m1-bundle "$manifest_case" 'checksums.txt|checksums.txt.sigstore.json) return 0 ;;')"
expect_status 1 "$mutant" --unit-classify-attestation assay-v5.3.0-build-provenance.sigstore.json 404
mutant="$(manifest_mutant m1-checksums "$manifest_case" \
  '"assay-v${VERSION}-build-provenance.sigstore.json"|checksums.txt.sigstore.json) return 0 ;;')"
expect_status 1 "$mutant" --unit-classify-attestation checksums.txt 404 5.3.0
mutant="$(manifest_mutant m1-checksums-bundle "$manifest_case" \
  '"assay-v${VERSION}-build-provenance.sigstore.json"|checksums.txt) return 0 ;;')"
expect_status 1 "$mutant" --unit-classify-attestation checksums.txt.sigstore.json 404 5.3.0
# M2: a glob would swallow near misses.
mutant="$(manifest_mutant m2-glob "$manifest_case" \
  '"assay-v${VERSION}-build-provenance.sigstore.json"|checksums.txt*|*.sigstore.json) return 0 ;;')"
expect_status 0 "$mutant" --unit-classify-attestation checksums.txt.sha256 404 5.3.0
# M3: ignoring the explicit version would accept another release's bundle.
mutant="$(manifest_mutant m3-version "  if [[ \$# -eq 2 ]]; then
    version=\"\$(release_normalize_version \"\$2\")\" || return 1" "  if false; then
    version=\"\$(release_normalize_version \"\$2\")\" || return 1")"
expect_status 0 "$mutant" --unit-classify-attestation assay-v9.9.9-build-provenance.sigstore.json 404 5.3.0
# M4: treating every 404 as expected-absent would pass a missing payload attestation.
mutant="$(manifest_mutant m4-every-404 '      if expected_absent_attestation "$name"; then' '      if true; then')"
expect_status 0 "$mutant" --unit-classify-attestation assay-v5.3.0-x86_64-unknown-linux-gnu.tar.gz 404

printf 'PASS: verify-release offline contract tests\n'
