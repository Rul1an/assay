#!/usr/bin/env bash
# Mutation anchors intentionally preserve literal shell and Actions expressions.
# shellcheck disable=SC2016
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKFLOW="${WORKFLOW:-${ROOT}/.github/workflows/published-release-golden-path.yml}"
DRIVER="${DRIVER:-${ROOT}/scripts/ci/published-release-golden-path.sh}"
MANIFEST="${MANIFEST:-${ROOT}/scripts/ci/fixtures/published-release-golden-path/v1/harness-manifest.json}"
RELEASE_WORKFLOW="${RELEASE_WORKFLOW:-${ROOT}/.github/workflows/release.yml}"
CHECKER="${ROOT}/scripts/ci/check-published-release-golden-path-contract.py"
EXAMPLE_RUN="${EXAMPLE_RUN:-${ROOT}/examples/privileged-action-gate/run.sh}"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

[[ -f "$WORKFLOW" ]] || fail "missing published-release golden-path workflow"
[[ -f "$DRIVER" ]] || fail "missing published-release golden-path driver"
[[ -f "$MANIFEST" ]] || fail "missing published-release golden-path harness manifest"
[[ -f "$RELEASE_WORKFLOW" ]] || fail "missing release workflow"
[[ -f "$CHECKER" ]] || fail "missing published-release golden-path checker"
[[ -f "$EXAMPLE_RUN" ]] || fail "missing privileged-action-gate example"

# Own scratch before the early command-resolution probes can fail. Keep their allocations under
# this one root, so exit cleanup cannot remove another run's files from TMPDIR.
contract_scratch="$(mktemp -d "${TMPDIR:-/tmp}/assay-golden-path-contract.XXXXXX")"
trap 'rm -rf "$contract_scratch"' EXIT

test_required_command_resolution_survives_path_restriction() {
  local scratch ambient host_python resolver_script assignment_script output expected_relative
  scratch="$(mktemp -d "$contract_scratch/command-resolution.XXXXXX")"
  ambient="$scratch/ambient"
  host_python="$(command -v python3)"
  resolver_script="$scratch/resolver.sh"
  assignment_script="$scratch/assignment.sh"
  output="$scratch/output.json"
  mkdir -p "$ambient" "$scratch/results" "$scratch/work/relative-bin" \
    "$scratch/decoy/relative-bin"
  expected_relative="$(CDPATH='' cd -P -- "$scratch/work/relative-bin" >/dev/null && pwd -P)/python-only"
  cat >"$ambient/python-only" <<EOF
#!/bin/sh
exec "$host_python" "\$@"
EOF
  chmod 755 "$ambient/python-only"
  cp "$ambient/python-only" "$scratch/work/relative-bin/python-only"
  cat >"$scratch/decoy/relative-bin/python-only" <<'EOF'
#!/bin/sh
exit 97
EOF
  chmod 755 "$scratch/decoy/relative-bin/python-only"
  python3 - "$DRIVER" "$resolver_script" "$assignment_script" <<'PY'
import pathlib, sys

source, destination, assignment_path = map(pathlib.Path, sys.argv[1:])
lines = source.read_text(encoding="utf-8").splitlines()
marker = "resolve_required_command() {"
try:
    start = lines.index(marker)
except ValueError:
    raise SystemExit("resolve_required_command function is missing")
body = []
for line in lines[start:]:
    body.append(line)
    if line == "}":
        break
else:
    raise SystemExit("resolve_required_command function is unterminated")
destination.write_text("\n".join(body) + "\n", encoding="utf-8")
assignment = 'PYTHON_BIN="$(resolve_required_command "$PYTHON_BIN")"'
if lines.count(assignment) != 1:
    raise SystemExit("PYTHON_BIN must be resolved exactly once")
assignment_path.write_text(assignment + "\n", encoding="utf-8")
PY
  cat >>"$resolver_script" <<EOF
fail() { printf '%s\n' "FAIL: \$*" >&2; exit 1; }
PATH="$ambient"
PYTHON_BIN=python-only
source "$assignment_script"
[[ "\$PYTHON_BIN" = /* ]] || fail "resolved interpreter is not absolute"
PATH=/usr/bin:/bin
results="$scratch/results"
commands_file="\$results/commands.ndjson"
version=0.0.0
source "$ROOT/scripts/ci/lib/published-release-capture.sh"
run_capture "post-path-restriction" 0 "$output" "\$results/stderr" \
  "\$PYTHON_BIN" -c 'print("resolved")'
cd "$scratch/work"
PATH=relative-bin
CDPATH="$scratch/decoy"
PYTHON_BIN=python-only
source "$assignment_script"
[[ "\$PYTHON_BIN" = /* ]] || fail "relative PATH entry did not resolve absolutely"
[[ "\$PYTHON_BIN" == "$expected_relative" ]] \
  || fail "CDPATH changed the admitted interpreter identity"
EOF
  /bin/bash "$resolver_script" || return $?
  [[ "$(tr -d '\r\n' <"$output")" == resolved ]] \
    || fail "resolved interpreter did not survive the restricted PATH"
  grep -F '"name":"post-path-restriction"' "$scratch/results/commands.ndjson" >/dev/null \
    || fail "post-restriction command was not recorded"
}

test_required_command_resolution_survives_path_restriction

expect_cdpath_clear_mutation_failure() {
  local mutated
  mutated="$(mktemp "$contract_scratch/command-resolution-mutant.XXXXXX")"
  python3 - "$DRIVER" "$mutated" <<'PY'
import pathlib, sys

source, destination = map(pathlib.Path, sys.argv[1:])
text = source.read_text(encoding="utf-8")
guard = "CDPATH='' cd -P --"
if text.count(guard) != 1:
    raise SystemExit("CDPATH guard must occur exactly once")
destination.write_text(text.replace(guard, "cd -P --", 1), encoding="utf-8")
PY
  if (DRIVER="$mutated" test_required_command_resolution_survives_path_restriction) \
      >/dev/null 2>&1; then
    fail "removing the CDPATH guard survived the path-identity probe"
  fi
}

expect_cdpath_clear_mutation_failure

python3 - "$ROOT" "$MANIFEST" <<'PY'
import json
import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

root = pathlib.Path(sys.argv[1])
manifest = json.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
paths = [row["path"] for row in manifest["files"]]
expected = {row["path"]: row["sha256"] for row in manifest["files"]}
# The manifest's own bytes are digest-addressed too (run-pin manifest_sha256): run 36557884364 recorded
# a CRLF digest on Windows because only the listed files were pinned to LF.
manifest_relative = pathlib.Path(sys.argv[2]).resolve().relative_to(root.resolve()).as_posix()
expected[manifest_relative] = hashlib.sha256((root / manifest_relative).read_bytes()).hexdigest()
paths = paths + [manifest_relative]


def run(*args, cwd=None):
    nested_git_env = os.environ.copy()
    for name in tuple(nested_git_env):
        if name.startswith("GIT_"):
            nested_git_env.pop(name)
    subprocess.run(
        args,
        cwd=cwd,
        check=True,
        env=nested_git_env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def windows_checkout_mismatches(attribute_override=None):
    with tempfile.TemporaryDirectory(prefix="assay-harness-eol-") as temporary:
        temporary = pathlib.Path(temporary)
        seed = temporary / "seed"
        checkout = temporary / "checkout"
        seed.mkdir()
        shutil.copy2(root / ".gitattributes", seed / ".gitattributes")
        if attribute_override is not None:
            with (seed / ".gitattributes").open("a", encoding="utf-8") as output:
                output.write(attribute_override + "\n")
        for relative in paths:
            destination = seed / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(root / relative, destination)
        run("git", "init", "-q", cwd=seed)
        run("git", "config", "user.name", "Assay contract test", cwd=seed)
        run("git", "config", "user.email", "contract-test@example.invalid", cwd=seed)
        run("git", "config", "core.autocrlf", "false", cwd=seed)
        run("git", "add", ".gitattributes", *paths, cwd=seed)
        run("git", "commit", "-qm", "fixture", cwd=seed)
        run("git", "clone", "-q", "--no-checkout", str(seed), str(checkout))
        run("git", "config", "core.autocrlf", "true", cwd=checkout)
        run("git", "checkout", "-q", "--force", "HEAD", cwd=checkout)
        return [
            relative
            for relative in paths
            if hashlib.sha256((checkout / relative).read_bytes()).hexdigest()
            != expected[relative]
        ]


mismatches = windows_checkout_mismatches()
if mismatches:
    raise SystemExit(
        "Windows-like checkout changed digest-addressed harness bytes: "
        + ", ".join(mismatches)
    )

for added in ("scripts/ci/published_release_installer.py", "scripts/ci/cosign_release_pin.py", "docs/guides/installed-release-journey.md",
              manifest_relative):
    if windows_checkout_mismatches(f"{added} !eol") != [added]:
        raise SystemExit("missing LF attribute mutation did not change actual bytes: " + added)

mutated_path = paths[0]
mutated = windows_checkout_mismatches(f"{mutated_path} text eol=crlf")
if mutated != [mutated_path]:
    raise SystemExit(
        "harness EOL mutation did not bite at the named path: " + repr(mutated)
    )

completed = subprocess.run(
    ["git", "-C", str(root), "check-attr", "-z", "eol", "--", *paths],
    check=True,
    stdout=subprocess.PIPE,
)
fields = completed.stdout.decode("utf-8").split("\0")
if fields[-1] == "":
    fields.pop()
if len(fields) != 3 * len(paths):
    raise SystemExit("unexpected git check-attr output for harness manifest")
attributes = {
    fields[index]: (fields[index + 1], fields[index + 2])
    for index in range(0, len(fields), 3)
}
missing = [
    path
    for path in paths
    if attributes.get(path) != ("eol", "lf")
]
if missing:
    raise SystemExit(
        "digest-addressed harness paths must declare eol=lf: " + ", ".join(missing)
    )
PY

if grep -q 'subprocess[.]run' "$CHECKER"; then
  fail "golden-path checker must stay parse-only; do not execute the driver"
fi

python3 "$CHECKER" \
  --workflow "$WORKFLOW" \
  --release-workflow "$RELEASE_WORKFLOW" \
  --driver "$DRIVER" \
  --manifest "$MANIFEST" \
  --source-root "$ROOT"
bash "$ROOT/scripts/ci/test-release-attestation-enforce.sh"
bash "$ROOT/scripts/ci/test-release-proof-kit-build.sh"
PYTHONPATH="$ROOT/scripts/ci" python3 "$ROOT/scripts/ci/test_safe_extract_release_archive.py"
PYTHONPATH="$ROOT/scripts/ci" python3 "$ROOT/scripts/ci/test_bounded_download.py"
PYTHONPATH="$ROOT/scripts/ci" python3 "$ROOT/scripts/ci/test_published_release_proxy_phase.py"
python3 "$ROOT/scripts/ci/test_published_release_offline_phase.py"
PYTHONPATH="$ROOT/scripts/ci" python3 "$ROOT/scripts/ci/test_published_release_session_phase.py"
python3 "$ROOT/scripts/ci/test_published_release_diagnostics.py"
PYTHONPATH="$ROOT/scripts/ci" python3 "$ROOT/scripts/ci/test_published_release_request_cases.py"

scratch="$contract_scratch"
verifier_call='bash "$harness_root/scripts/ci/release_attestation_enforce.sh" '"\\"
workflow_driver_call='          bash scripts/ci/published-release-golden-path.sh '"\\"
workflow_driver_decoy=$'          # bash scripts/ci/published-release-golden-path.sh\n          echo skipped-reviewed-driver '"\\"

# Injected sysctl. `mode` is a literal value, `unknown` for the Intel
# "unknown oid '<queried oid>'" failure (exit 1, the message macOS sysctl
# prints), or `foreign` for that same failure naming a different OID.
write_target_gate_sysctl() {
  local path="$1" translated="$2" arm64_mode="$3"
  cat >"$path" <<EOF
#!/bin/sh
[ "\$1" = -n ] || exit 1
oid="\$2"
case "\$oid" in
  sysctl.proc_translated) mode='${translated}' ;;
  hw.optional.arm64) mode='${arm64_mode}' ;;
  *) exit 1 ;;
esac
if [ "\$mode" = unknown ]; then
  printf '%s\n' "sysctl: unknown oid '\$oid'" >&2
  exit 1
fi
if [ "\$mode" = foreign ]; then
  printf '%s\n' "sysctl: unknown oid 'hw.foo'" >&2
  exit 1
fi
printf '%s\n' "\$mode"
EOF
  chmod 755 "$path"
}

# Trusted-repo behavioral probe: execute an authored driver mutant with a
# scrubbed env and record both the archives select_linux_journey_product_archives
# persisted and the asset names download_release_asset actually received.
# The default checker is parse-only and must not run this path.
run_selected_archive_probe() {
  local driver_file="$1" host_machine="$2" requested_target="$3" out_dir="$4"
  local host_os="${5:-Linux}" translated="${6:-0}"
  local digest_hex="${7:-2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881}"
  local probe scratch bindir host_python host_jq arm64_mode
  host_python="$(command -v python3)"
  host_jq="$(command -v jq)"
  [[ -n "$host_python" && -n "$host_jq" ]] \
    || fail "trusted probe needs host python3 and jq"
  probe="$(mktemp -d "${out_dir}/probe.XXXXXX")"
  scratch="$probe/tree"
  mkdir -p "$scratch/scripts/ci/lib" \
    "$scratch/scripts/ci/fixtures/published-release-golden-path/v1" \
    "$scratch/bin" "$out_dir"
  cp "$driver_file" "$scratch/scripts/ci/published-release-golden-path.sh"
  chmod +x "$scratch/scripts/ci/published-release-golden-path.sh"
  cp "$ROOT/scripts/ci/lib/published-release-capture.sh" \
    "$scratch/scripts/ci/lib/published-release-capture.sh"
  # Smallest valid download stub: write one fixture byte, no network.
  cat >"$scratch/scripts/ci/bounded_download.py" <<'PY'
def download(url, dest, max_bytes):
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(b"x")
PY
  "$host_python" - "$scratch" <<'PY'
import hashlib, json, pathlib, sys

root = pathlib.Path(sys.argv[1])
files = []
for relative in (
    "scripts/ci/lib/published-release-capture.sh",
    "scripts/ci/bounded_download.py",
):
    files.append({
        "path": relative,
        "sha256": hashlib.sha256((root / relative).read_bytes()).hexdigest(),
    })
manifest = {
    "schema": "assay.published_release_golden_path.harness.v1",
    "files": files,
}
path = root / "scripts/ci/fixtures/published-release-golden-path/v1/harness-manifest.json"
path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY
  cat >"$scratch/bin/uname" <<EOF
#!/bin/sh
case "\$1" in
  -m) printf '%s\n' '${host_machine}' ;;
  -s) printf '%s\n' '${host_os}' ;;
  *) exit 1 ;;
esac
EOF
  chmod 755 "$scratch/bin/uname"
  arm64_mode=unknown
  if [[ "$host_machine" == arm64 ]]; then
    arm64_mode=1
  fi
  write_target_gate_sysctl "$scratch/bin/sysctl" "$translated" "$arm64_mode"
  cat >"$scratch/bin/gh" <<'EOF'
#!/bin/sh
[ "$1" = api ] || exit 1
case "$2" in
  */releases/tags/*)
    printf '%s\n' '{"draft":false,"prerelease":false,"assets":[]}'
    ;;
  */git/ref/tags/*)
    printf '%s\n' '{"object":{"type":"commit","sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}'
    ;;
  *)
    exit 1
    ;;
esac
EOF
  chmod 755 "$scratch/bin/gh"
  "$host_python" - "$scratch/bin/jq" "$host_python" "$host_jq" <<'PY'
import pathlib, sys

path, host_python, host_jq = sys.argv[1:]
path = pathlib.Path(path)
path.write_text(
    f"#!{host_python}\n"
    "import os, sys\n"
    "args = sys.argv[1:]\n"
    "name = None\n"
    "for index, arg in enumerate(args[:-1]):\n"
    "    if arg == '--arg' and args[index + 1] == 'name' and index + 2 < len(args):\n"
    "        name = args[index + 2]\n"
    "        break\n"
    f"host_jq = {host_jq!r}\n"
    "if name is None:\n"
    "    os.execv(host_jq, [host_jq, *args])\n"
    "program = next((arg for arg in args if arg.startswith('.') or arg.startswith('[')), '')\n"
    "if 'length' in program:\n"
    "    print('1')\n"
    "elif '.size' in program:\n"
    "    print('1')\n"
    "elif '.digest' in program:\n"
    "    print('sha256:2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881')\n"
    "elif 'browser_download_url' in program:\n"
    "    print(f'https://github.com/Rul1an/assay/releases/download/v0.0.0/{name}')\n"
    "else:\n"
    "    os.execv(host_jq, [host_jq, *args])\n",
    encoding="utf-8",
)
path.chmod(0o755)
PY
  : >"$probe/sha256sum.log"
  cat >"$scratch/bin/sha256sum" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >> '${probe}/sha256sum.log'
exit 1
EOF
  chmod 755 "$scratch/bin/sha256sum"
  printf '%s\n' '#!/bin/sh' 'exit 1' >"$scratch/bin/curl"
  chmod 755 "$scratch/bin/curl"
  bindir="$scratch/bin"
  verified_args=()
  if [[ "$host_os" == Darwin ]]; then
    local verified="$probe/verified-incoming"
    local archive="assay-v0.0.0-${requested_target}.tar.gz"
    mkdir -p "$verified"
    printf 'x' >"$verified/$archive"
    printf '%s\n' "$digest_hex" >"$verified/$archive.sha256"
    printf '%s\n' 'https://github.com/Rul1an/assay/.github/workflows/release.yml@refs/tags/v0.0.0' \
      >"$verified/certificate-identity.txt"
    verified_args=(--verified-cli-dir "$verified")
  fi
  env -i \
    PATH="$bindir:/usr/bin:/bin" \
    GH_BIN="$bindir/gh" \
    JQ_BIN="$bindir/jq" \
    PYTHON_BIN="$host_python" \
    SYSCTL_BIN="$bindir/sysctl" \
    HOME="$probe/home" \
    /bin/bash "$scratch/scripts/ci/published-release-golden-path.sh" \
      --release-tag v0.0.0 \
      --harness-sha aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
      --workflow-run-id 1 \
      --workflow-run-attempt 1 \
      --run-root "$probe/run" \
      --target "$requested_target" \
      ${verified_args[@]+"${verified_args[@]}"} \
      >"$probe/stdout" 2>"$probe/stderr" || true
  if [[ ! -f "$probe/run/results/journey-cli-asset.txt" || ! -f "$probe/run/results/journey-mcp-asset.txt" ]]; then
    fail "selected-archive probe wrote no archive names (stderr=$(tr '\n' ' ' <"$probe/stderr"))"
  fi
  cp "$probe/run/results/journey-cli-asset.txt" "$out_dir/observed-cli-asset.txt"
  cp "$probe/run/results/journey-mcp-asset.txt" "$out_dir/observed-mcp-asset.txt"
  cp "$probe/stderr" "$out_dir/probe-stderr.txt"
  if [[ -f "$probe/run/results/journey-downloaded-assets.txt" ]]; then
    cp "$probe/run/results/journey-downloaded-assets.txt" "$out_dir/observed-downloaded-assets.txt"
  fi
  cp "$probe/sha256sum.log" "$out_dir/sha256sum.log"
}

expect_selected_archive_clean() {
  local case_root="$scratch/selected-archive-clean"
  local cli mcp
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  run_selected_archive_probe "$case_root/driver.sh" aarch64 aarch64-unknown-linux-gnu "$case_root"
  cli="$(cat "$case_root/observed-cli-asset.txt")"
  mcp="$(cat "$case_root/observed-mcp-asset.txt")"
  if [[ "$cli" != *aarch64-unknown-linux-gnu* || "$cli" == *x86_64-unknown-linux-gnu* || \
        "$mcp" != *aarch64-unknown-linux-gnu* || "$mcp" == *x86_64-unknown-linux-gnu* ]]; then
    fail "clean selected-archive probe drifted: cli=$cli mcp=$mcp"
  fi
}

expect_selected_archive_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  local cli mcp
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  python3 - "$case_root/driver.sh" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"selected-archive mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  run_selected_archive_probe "$case_root/driver.sh" aarch64 aarch64-unknown-linux-gnu "$case_root"
  cli="$(cat "$case_root/observed-cli-asset.txt")"
  mcp="$(cat "$case_root/observed-mcp-asset.txt")"
  if [[ "$cli" == *aarch64-unknown-linux-gnu* && "$cli" != *x86_64-unknown-linux-gnu* && \
        "$mcp" == *aarch64-unknown-linux-gnu* && "$mcp" != *x86_64-unknown-linux-gnu* ]]; then
    fail "mutation stayed green: $name (cli=$cli mcp=$mcp)"
  fi
  echo "ok: selected-archive probe red $name"
}

read_download_consumer_args() {
  local case_root="$1"
  if [[ ! -f "$case_root/observed-downloaded-assets.txt" ]]; then
    fail "download consumer was not reached (cli=$(cat "$case_root/observed-cli-asset.txt") mcp=$(cat "$case_root/observed-mcp-asset.txt") stderr=$(tr '\n' ' ' <"$case_root/probe-stderr.txt"))"
  fi
  down_cli="$(sed -n '1p' "$case_root/observed-downloaded-assets.txt")"
  [[ "$(wc -l <"$case_root/observed-downloaded-assets.txt" | tr -d ' ')" == 1 ]] \
    || fail "same-archive companion must use exactly one actual download"
  down_mcp="$down_cli" # Both products are consumed from the one verified CLI archive.
}

expect_download_consumer_clean() {
  local case_root="$scratch/download-consumer-clean"
  local cli mcp other
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  run_selected_archive_probe "$case_root/driver.sh" aarch64 aarch64-unknown-linux-gnu "$case_root"
  cli="$(cat "$case_root/observed-cli-asset.txt")"
  mcp="$(cat "$case_root/observed-mcp-asset.txt")"
  read_download_consumer_args "$case_root"
  if [[ -z "$down_cli" || -z "$down_mcp" ]]; then
    fail "download consumer missed CLI or MCP argument: downloaded=$(tr '\n' ' ' <"$case_root/observed-downloaded-assets.txt")"
  fi
  if [[ "$down_cli" != "$cli" || "$down_mcp" != "$mcp" ]]; then
    fail "download consumer args != selected names: down_cli=$down_cli cli=$cli down_mcp=$down_mcp mcp=$mcp"
  fi
  if [[ "$down_cli" != *aarch64-unknown-linux-gnu* || "$down_mcp" != *aarch64-unknown-linux-gnu* ]]; then
    fail "download consumer args lost expected target: down_cli=$down_cli down_mcp=$down_mcp"
  fi
  other="x86_64-unknown-linux-gnu"
  if [[ "$down_cli" == *"$other"* || "$down_mcp" == *"$other"* ]]; then
    fail "download consumer args contained other-arch $other: down_cli=$down_cli down_mcp=$down_mcp"
  fi
  echo "ok: download-consumer probe clean down_cli=$down_cli down_mcp=$down_mcp"
}

expect_download_consumer_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  local cli mcp
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  python3 - "$case_root/driver.sh" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"download-consumer mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  run_selected_archive_probe "$case_root/driver.sh" aarch64 aarch64-unknown-linux-gnu "$case_root"
  cli="$(cat "$case_root/observed-cli-asset.txt")"
  mcp="$(cat "$case_root/observed-mcp-asset.txt")"
  if grep -Fq "companion source must be the selected CLI archive" "$case_root/probe-stderr.txt"; then
    [[ ! -f "$case_root/observed-downloaded-assets.txt" ]] \
      || fail "companion-source refusal occurred after downloading"
    echo "ok: download-consumer probe red $name: mismatched companion refused before download"
    return
  fi
  read_download_consumer_args "$case_root"
  if [[ "$down_cli" == "$cli" && "$down_mcp" == "$mcp" ]]; then
    fail "mutation stayed green: $name (selected cli=$cli mcp=$mcp downloaded cli=$down_cli mcp=$down_mcp)"
  fi
  echo "ok: download-consumer probe red $name selected_cli=$cli selected_mcp=$mcp down_cli=$down_cli down_mcp=$down_mcp"
}

expect_mutation_failure() {
  local name="$1" target="$2" old="$3" new="$4" expected="$5" refresh_path="${6:-}"
  local second_old="${7:-}" second_new="${8:-}" mode="${9:-red}"
  local case_root="$scratch/$name"
  mkdir -p "$case_root"
  cp "$WORKFLOW" "$case_root/workflow.yml"
  cp "$RELEASE_WORKFLOW" "$case_root/release.yml"
  cp "$DRIVER" "$case_root/driver.sh"
  cp "$MANIFEST" "$case_root/manifest.json"
  python3 - "$MANIFEST" "$ROOT" "$case_root" <<'PY'
import json, pathlib, shutil, sys
manifest_path, source_root, destination_root = map(pathlib.Path, sys.argv[1:])
for row in json.loads(manifest_path.read_text(encoding="utf-8"))["files"]:
    relative = pathlib.PurePosixPath(row["path"])
    source = source_root.joinpath(*relative.parts)
    destination = destination_root.joinpath(*relative.parts)
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
PY
  python3 - "$case_root/$target" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if [[ -n "$second_old" ]]; then
    python3 - "$case_root/$target" "$second_old" "$second_new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"second mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  fi
  if [[ -n "$refresh_path" ]]; then
    python3 - "$case_root/manifest.json" "$case_root/$target" "$refresh_path" <<'PY'
import hashlib, json, pathlib, sys
manifest_path, changed_path = map(pathlib.Path, sys.argv[1:3])
logical_path = sys.argv[3]
manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
rows = [row for row in manifest["files"] if row["path"] == logical_path]
if len(rows) != 1:
    raise SystemExit(f"refresh path is not unique in manifest: {logical_path}")
rows[0]["sha256"] = hashlib.sha256(changed_path.read_bytes()).hexdigest()
manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY
  fi
  if [[ "$mode" == "green" ]]; then
    if ! python3 "$CHECKER" \
        --workflow "$case_root/workflow.yml" \
        --release-workflow "$case_root/release.yml" \
        --driver "$case_root/driver.sh" \
        --manifest "$case_root/manifest.json" \
        --source-root "$case_root" >"$case_root/output" 2>&1; then
      cat "$case_root/output" >&2
      fail "comment-only control went red: $name"
    fi
    return
  fi
  if python3 "$CHECKER" \
      --workflow "$case_root/workflow.yml" \
      --release-workflow "$case_root/release.yml" \
      --driver "$case_root/driver.sh" \
      --manifest "$case_root/manifest.json" \
      --source-root "$case_root" >"$case_root/output" 2>&1; then
    fail "mutation stayed green: $name"
  fi
  grep -F "$expected" "$case_root/output" >/dev/null \
    || fail "mutation $name missed expected guard: $expected"
}

copy_offline_helper_case() {
  local case_root="$1"
  mkdir -p "$case_root/scripts/ci"
  cp "$ROOT/scripts/ci/published_release_offline_phase.py" \
    "$case_root/scripts/ci/published_release_offline_phase.py"
  cp "$ROOT/scripts/ci/published_release_offline_windows.py" \
    "$case_root/scripts/ci/published_release_offline_windows.py"
  cp "$ROOT/scripts/ci/test_published_release_offline_phase.py" \
    "$case_root/scripts/ci/test_published_release_offline_phase.py"
  cp "$ROOT/.pre-commit-config.yaml" "$case_root/.pre-commit-config.yaml"
  mkdir -p "$case_root/.github/workflows"
  cp "$ROOT/.github/workflows/windows-offline-phase-proof.yml" \
    "$case_root/.github/workflows/windows-offline-phase-proof.yml"
}

expect_offline_helper_behavior_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  copy_offline_helper_case "$case_root"
  python3 - "$case_root/scripts/ci/published_release_offline_phase.py" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"offline helper mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if python3 "$case_root/scripts/ci/test_published_release_offline_phase.py" \
      >"$case_root/output" 2>&1; then
    fail "offline helper mutation stayed green: $name"
  fi
}

expect_offline_helper_noop_green() {
  local case_root="$scratch/offline-helper-noop-control"
  copy_offline_helper_case "$case_root"
  if ! python3 "$case_root/scripts/ci/test_published_release_offline_phase.py" \
      >"$case_root/output" 2>&1; then
    cat "$case_root/output" >&2
    fail "offline helper no-op control went red"
  fi
}

expect_windows_launcher_behavior_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  copy_offline_helper_case "$case_root"
  python3 - "$case_root/scripts/ci/published_release_offline_windows.py" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"Windows launcher mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if python3 "$case_root/scripts/ci/test_published_release_offline_phase.py" \
      >"$case_root/output" 2>&1; then
    fail "Windows launcher mutation stayed green: $name"
  fi
}

copy_proxy_helper_case() {
  local case_root="$1"
  # Copy the declared source graph, not a stale handwritten subset of imports.
  python3 - "$MANIFEST" "$ROOT" "$case_root" <<'PYCASE'
import json, pathlib, shutil, sys
manifest, root, destination = map(pathlib.Path, sys.argv[1:])
paths = [row["path"] for row in json.loads(manifest.read_text())["files"]]
paths.append("scripts/ci/test_published_release_proxy_phase.py")
for relative in paths:
    output = destination / relative
    output.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(root / relative, output)
PYCASE
}

expect_proxy_helper_behavior_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  copy_proxy_helper_case "$case_root"
  python3 - "$case_root/scripts/ci/published_release_proxy_phase.py" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"proxy helper mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if python3 "$case_root/scripts/ci/test_published_release_proxy_phase.py" \
      >"$case_root/output" 2>&1; then
    fail "proxy helper mutation stayed green: $name"
  fi
}

expect_windows_proxy_launcher_behavior_failure() {
  local name="$1" old="$2" new="$3"
  local case_root="$scratch/$name"
  copy_proxy_helper_case "$case_root"
  python3 - "$case_root/scripts/ci/published_release_offline_windows.py" "$old" "$new" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old, new = sys.argv[2:]
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"Windows proxy launcher mutation anchor count for {old!r}: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if python3 "$case_root/scripts/ci/test_published_release_proxy_phase.py" \
      >"$case_root/output" 2>&1; then
    fail "Windows proxy launcher mutation stayed green: $name"
  fi
}

expect_windows_proxy_launcher_noop_green() {
  local case_root="$scratch/windows-proxy-launcher-noop-control"
  copy_proxy_helper_case "$case_root"
  if ! python3 "$case_root/scripts/ci/test_published_release_proxy_phase.py" \
      >"$case_root/output" 2>&1; then
    cat "$case_root/output" >&2
    fail "Windows proxy launcher no-op control went red"
  fi
}

# Hosted run 36474315305 failed on Linux and macOS x86_64 because the driver's
# append-only ledger reached the request-case helper, which refused it as a stale
# output. Execute the driver's own ledger lines and supplementary proxy block,
# verbatim, against the real helper so that composition cannot regress unseen.
test_driver_ledger_composes_with_request_case() {
  local helper_root="${1:-$ROOT}" case_root
  case_root="$(mktemp -d "$scratch/driver-proxy-composition.XXXXXX")"
  mkdir -p "$case_root/results" "$case_root/bin"
  python3 - "$DRIVER" "$case_root/driver-segment.sh" <<'PY'
import pathlib, sys

source, destination = map(pathlib.Path, sys.argv[1:])
lines = source.read_text(encoding="utf-8").splitlines()
ledger = ['commands_file="$results/commands.ndjson"', ': >"$commands_file"']
for line in ledger:
    if lines.count(line) != 1:
        raise SystemExit(f"driver ledger line must occur exactly once: {line}")
start = lines.index('decisions="$results/decisions.ndjson"')
end = next(i for i, line in enumerate(lines) if i > start and 'enforcement decision identity or semantics drifted' in line)
block = lines[start:end + 1]
if sum('--expect deny' in line for line in block) != 1:
    raise SystemExit("driver proxy block must pass --expect deny exactly once")
destination.write_text("\n".join(ledger + ["__PRIOR_STEP__"] + block) + "\n", encoding="utf-8")
PY
  # Absolute interpreter: the restricted PATH below need not contain python3.
  { printf '#!%s\n' "$(command -v python3)"; cat <<'PY'; } >"$case_root/bin/assay-mcp-server"
import json, pathlib, sys
args = sys.argv[1:]
pathlib.Path(args[args.index('--enforcement-decision-out') + 1]).write_text(json.dumps({
    'schema': 'assay.enforcement_decision.v0', 'decision': 'deny', 'reason': 'no_declared_allowance',
    'tool': {'name': 'github.add_deploy_key'},
    'action': {'target': {'provider': 'github', 'owner': 'acme', 'repo': 'prod-app'}}}) + '\n')
pathlib.Path(args[args.index('--denied-call-observation-out') + 1]).write_text('{}\n')
# Hosted order (run 36492337364): the proxy's own deny overtakes the upstream initialize reply.
held = None
for line in sys.stdin:
    request_id = json.loads(line).get('id')
    if request_id == 1:
        held = json.dumps({'jsonrpc': '2.0', 'id': 1, 'result': {'protocolVersion': '2024-11-05'}})
    if request_id == 9:
        print(json.dumps({'jsonrpc': '2.0', 'id': 9, 'error': {'code': -31999, 'message': 'denied',
              'data': {'origin': 'assay-proxy', 'reason': 'no_declared_allowance'}}}), flush=True)
        if held is not None:
            print(held, flush=True)
PY
  chmod 0755 "$case_root/bin/assay-mcp-server"
  local prior='run_capture "prior-step" 0 "$results/prior.out" "$results/prior.err" "$PYTHON_BIN" -c "print(1)"'
  python3 - "$case_root/driver-segment.sh" "$prior" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
path.write_text(path.read_text(encoding="utf-8").replace("__PRIOR_STEP__", sys.argv[2], 1), encoding="utf-8")
PY
  cat >"$case_root/run.sh" <<EOF
set -euo pipefail
fail() { printf '%s\n' "FAIL: \$*" >&2; exit 1; }
PATH="$case_root/bin:/usr/bin:/bin"
PYTHON_BIN="$(command -v python3)"
JQ_BIN="$(command -v jq)"
harness_root="$helper_root"
packaged_fixture="$ROOT/examples/privileged-action-gate"
results="$case_root/results"
version=0.0.0
source "$ROOT/scripts/ci/lib/published-release-capture.sh"
source "$case_root/driver-segment.sh"
EOF
  /bin/bash "$case_root/run.sh" >"$case_root/output" 2>&1 || {
    cat "$case_root/output" >&2
    return 1
  }
  python3 - "$case_root/results/commands.ndjson" <<'PY' || return 1
import json, pathlib, sys
rows = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()]
names = [row.get("name") for row in rows]
if names != ["prior-step", "proxy-enforce"] or rows[1].get("exit_code") != 0:
    raise SystemExit(f"driver ledger was not preserved and extended: {names}")
PY
}

test_driver_ledger_composes_with_request_case \
  || fail "driver ledger and request-case helper do not compose"

expect_driver_composition_mutation_red() {
  local case_root="$scratch/driver-composition-helper-mutant"
  copy_proxy_helper_case "$case_root"
  python3 - "$case_root/scripts/ci/published_release_proxy_phase.py" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
old = 'results / "proxy.jsonl", results / "proxy.stderr"'
new = 'results / "proxy.jsonl", results / "proxy.stderr", results / "commands.ndjson"'
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"freshness anchor count: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  if test_driver_ledger_composes_with_request_case "$case_root" 2>/dev/null; then
    fail "driver composition stayed green when the helper refuses the shared ledger"
  fi
}

expect_driver_composition_mutation_red

expect_mutation_failure \
  "preflight-call-commented" "driver.sh" \
  'run_published_release_session_product' '# run_published_release_session_product' \
  "driver must execute the tested pre-init session in the session cwd" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "preflight-uses-unverified-library" "driver.sh" \
  'source "$harness_root/scripts/ci/lib/published-release-capture.sh"' \
  'source "$ROOT/scripts/ci/lib/published-release-capture.sh"' \
  "driver must source the manifest-verified capture library exactly once" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "attestation-removed" "driver.sh" \
  'bash "$harness_root/scripts/ci/release_attestation_enforce.sh"' \
  'echo skipped-attestation' \
  "driver must execute the reviewed attestation verifier exactly once"

expect_mutation_failure \
  "attestation-suppressed" "driver.sh" \
  'bash "$harness_root/scripts/ci/release_attestation_enforce.sh"' \
  'bash "$harness_root/scripts/ci/release_attestation_enforce.sh" || true' \
  "driver suppresses a failure"

expect_mutation_failure \
  "ambient-home" "driver.sh" \
  'export HOME="$run_root/home"' 'export HOME="${HOME}"' \
  "driver lost disposable HOME"

expect_mutation_failure \
  "ambient-path" "driver.sh" \
  'export PATH="$install_root/bin:$PATH"' 'export PATH="/usr/bin:/bin"' \
  "driver lost installed-prefix PATH precedence"

expect_mutation_failure \
  "github-token-reaches-release-binaries" "driver.sh" \
  'unset GH_TOKEN GITHUB_TOKEN PYTHONPATH' ': # ambient environment retained' \
  "release binaries must not inherit GitHub credentials" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "preexisting-inspection" "driver.sh" \
  'assay evidence show --format json -- "$bundle"' \
  'assay evidence show --format json -- conformance/privileged-mcp-action-v0/vectors/ok-001.bundle.tar.gz' \
  "driver lost inspect produced bundle"

expect_mutation_failure \
  "provenance-collapsed" "driver.sh" \
  '"harness": {' '"release_harness": {' \
  "driver lost separate harness provenance"

expect_mutation_failure \
  "fixture-digest-drift" "manifest.json" \
  '4b489043fed724b332f9f216942778992270d85a89de4589c73a23fbb86aa48d' \
  '0b489043fed724b332f9f216942778992270d85a89de4589c73a23fbb86aa48d' \
  "harness digest drifted"

expect_mutation_failure \
  "artifact-omitted" "driver.sh" \
  '"tamper-verify.json", "enforcement.sarif",' \
  '"enforcement.sarif",' \
  "driver no longer requires retained artifact: tamper-verify.json"

expect_mutation_failure \
  "release-input-drift" "release.yml" \
  'release_tag: ${{ needs.release-contract.outputs.version }}' \
  'release_tag: v0.0.0' \
  "release transaction must pass its validated version"

expect_mutation_failure \
  "publication-wait-removed" "release.yml" \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract, release, publish-crates]' \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract]' \
  "published-release job must uniquely wait for crates.io publication"

expect_mutation_failure \
  "crates-wait-removed" "release.yml" \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract, release, publish-crates]' \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract, release]' \
  "published-release job must uniquely wait for crates.io publication"

expect_mutation_failure \
  "journey-condition-drifted" "release.yml" \
  $'    needs: [release-contract, release, publish-crates]\n    if: >-\n      (startsWith(github.ref, '"'"'refs/tags/v'"'"') && !contains(github.ref, '"'"'-rc'"'"') && !contains(github.ref, '"'"'-beta'"'"')) ||' \
  $'    needs: [release-contract, release, publish-crates]\n    if: >-\n      (startsWith(github.ref, '"'"'refs/tags/v'"'"') && !contains(github.ref, '"'"'-beta'"'"')) ||' \
  "published-release journey condition drifted from publish-crates condition"

expect_mutation_failure \
  "darwin-companion-selection-removed" "driver.sh" \
  'done < <(find "$cli_extract" -type f -name "$mcp_name")' \
  'done < <(find "$run_root" -type f -name "$mcp_name")' \
  "Darwin companion selection must be unique in the verified archive" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "darwin-companion-count-weakened" "driver.sh" \
  '[[ "${#mcp_candidates[@]}" -eq 1 ]] || fail "CLI archive must contain exactly one companion server"' \
  '[[ "${#mcp_candidates[@]}" -ge 1 ]] || fail "CLI archive must contain exactly one companion server"' \
  "Darwin companion selection must be unique in the verified archive" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "caller-failure-ignored" "release.yml" \
  $'    permissions:\n      contents: read\n    uses: ./.github/workflows/published-release-golden-path.yml' \
  $'    permissions:\n      contents: read\n    continue-on-error: true\n    uses: ./.github/workflows/published-release-golden-path.yml' \
  "release caller must not ignore failed published-release verification"

expect_mutation_failure \
  "caller-condition-disabled" "release.yml" \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract, release, publish-crates]\n    if: >-' \
  $'  published-release-golden-path:\n    name: Verify the published release journey\n    needs: [release-contract, release, publish-crates]\n    if: false' \
  "published-release job must have exactly one stable-release condition"

expect_mutation_failure \
  "linux-asset-drift" "driver.sh" \
  'cli_asset="assay-${1}-${2}.tar.gz"' \
  'cli_asset="assay-${1}-aarch64-apple-darwin.tar.gz"' \
  "Linux product asset assignment drifted"

expect_mutation_failure \
  "linux-asset-swapped-arch" "driver.sh" \
  'mcp_asset="$cli_asset"' \
  'mcp_asset="assay-mcp-server-${1}-x86_64-unknown-linux-gnu.tar.gz"' \
  "Linux product asset assignment drifted"

expect_mutation_failure \
  "host-arch-fallback-removed" "driver.sh" \
  '*) fail "unsupported host architecture for published Linux journey: $(uname -m)" ;;' \
  '*) printf "%s\\n" "x86_64-unknown-linux-gnu" ;;' \
  "driver lost unknown host refuse"

expect_mutation_failure \
  "claim-hardcodes-x86" "driver.sh" \
  'f"The attested release binaries completed the bounded {platform_claim} journey under the "' \
  '"The attested release binaries completed the bounded Linux x86_64 journey under the "' \
  "run-pin claim must not hardcode Linux x86_64 for every target"

expect_mutation_failure \
  "matrix-arm-row-removed" "workflow.yml" \
  '            target: aarch64-unknown-linux-gnu' \
  '            target: x86_64-pc-windows-msvc' \
  "Linux journey matrix must include aarch64-unknown-linux-gnu"

expect_mutation_failure \
  "matrix-artifact-name-collision" "workflow.yml" \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}' \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ inputs.release_tag }}-${{ github.sha }}' \
  "Linux journey artifact names must include matrix.target" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "linux-journey-upload-drops-hidden-files" "workflow.yml" \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n          include-hidden-files: true\n' \
  $'      - name: Retain the replayable journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n' \
  "published-linux-journey evidence upload must include the hidden files the driver indexes" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-journey-upload-drops-hidden-files" "workflow.yml" \
  $'      - name: Retain the replayable Darwin journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n          include-hidden-files: true\n' \
  $'      - name: Retain the replayable Darwin journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-${{ matrix.target }}-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n' \
  "published-darwin-journey evidence upload must include the hidden files the driver indexes" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "windows-journey-upload-drops-hidden-files" "workflow.yml" \
  $'      - name: Retain the replayable Windows journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-x86_64-pc-windows-msvc-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n          include-hidden-files: true\n' \
  $'      - name: Retain the replayable Windows journey evidence\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-release-golden-path-x86_64-pc-windows-msvc-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/assay-published-release-golden-path/results/\n          if-no-files-found: error\n' \
  "published-windows-journey evidence upload must include the hidden files the driver indexes" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "host-arch-arm-maps-to-x86" "driver.sh" \
  '    aarch64|arm64) printf '\''%s\n'\'' "aarch64-unknown-linux-gnu" ;;' \
  '    aarch64|arm64) printf '\''%s\n'\'' "x86_64-unknown-linux-gnu" ;;' \
  "Linux arm64 host mapping drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_selected_archive_clean

expect_checker_does_not_execute_driver() {
  local case_root="$scratch/checker-does-not-execute-driver"
  local canary="$case_root/canary.txt"
  mkdir -p "$case_root"
  cp "$WORKFLOW" "$case_root/workflow.yml"
  cp "$RELEASE_WORKFLOW" "$case_root/release.yml"
  cp "$DRIVER" "$case_root/driver.sh"
  cp "$MANIFEST" "$case_root/manifest.json"
  python3 - "$case_root/driver.sh" "$canary" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
canary = sys.argv[2]
old = (
    'printf \'%s\' "$target" >"$results/journey-target.txt"\n'
    'printf \'%s\' "$platform_claim" >"$results/journey-platform-claim.txt"'
)
new = old + f'\nprintf \'PROBE_EXECUTED\\n\' > "{canary}"\n'
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    raise SystemExit(f"execute-canary anchor count: {text.count(old)}")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
  python3 - "$case_root/manifest.json" "$case_root/driver.sh" <<'PY'
import hashlib, json, pathlib, sys
manifest_path, changed = map(pathlib.Path, sys.argv[1:])
manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
rows = [row for row in manifest["files"] if row["path"] == "scripts/ci/published-release-golden-path.sh"]
if len(rows) != 1:
    raise SystemExit("driver digest row is not unique")
rows[0]["sha256"] = hashlib.sha256(changed.read_bytes()).hexdigest()
manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY
  python3 "$CHECKER" \
      --workflow "$case_root/workflow.yml" \
      --release-workflow "$case_root/release.yml" \
      --driver "$case_root/driver.sh" \
      --manifest "$case_root/manifest.json" \
      --source-root "$ROOT" \
      >"$case_root/output" 2>&1 || true
  if [[ -f "$canary" ]]; then
    fail "parse-only checker executed the driver under review (canary written)"
  fi
}

expect_checker_does_not_execute_driver

expect_selected_archive_failure \
  "post-resolution-target-override" \
  $'  *) fail "unsupported published journey target: ${target}" ;;\nesac' \
  $'  *) fail "unsupported published journey target: ${target}" ;;\nesac\ntarget="x86_64-unknown-linux-gnu"\nplatform_claim="Linux x86_64"'

expect_mutation_failure \
  "matrix-arm-row-comment-only" "workflow.yml" \
  $'          - os: ubuntu-24.04-arm\n            label: Linux arm64\n            target: aarch64-unknown-linux-gnu' \
  $'          # - os: ubuntu-24.04-arm\n          #   label: Linux arm64\n          #   target: aarch64-unknown-linux-gnu' \
  "Linux journey matrix must include aarch64-unknown-linux-gnu" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "host-mismatch-comment-only" "driver.sh" \
  $'elif [[ "$target" != "$host_target" ]]; then\n  fail "requested target ${target} does not match host architecture (${host_target})"' \
  $'# elif [[ "$target" != "$host_target" ]]; then\n  # fail "requested target ${target} does not match host architecture (${host_target})"' \
  "driver lost host/target mismatch refuse" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "matrix-arm-runner-comment-only" "workflow.yml" \
  "          - os: ubuntu-24.04-arm" \
  $'          - os: ubuntu-latest\n          # ubuntu-24.04-arm' \
  "Linux arm64 journey must use ubuntu-24.04-arm" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "job-runs-on-not-matrix-os" "workflow.yml" \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey\n    runs-on: ${{ matrix.os }}' \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey\n    runs-on: ubuntu-latest' \
  "Linux journey job must set runs-on: \${{ matrix.os }}" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "linux-journey-job-if-false" "workflow.yml" \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey' \
  $'  published-linux-journey:\n    if: false\n    name: ${{ matrix.label }} post-publication journey' \
  "Linux journey job must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "linux-journey-exercise-if-false" "workflow.yml" \
  $'      - name: Exercise the attested published release\n        shell: bash' \
  $'      - name: Exercise the attested published release\n        if: false\n        shell: bash' \
  "Linux journey exercise step must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "linux-journey-exclude-decoy" "workflow.yml" \
  "            target: x86_64-unknown-linux-gnu" \
  "            target: aarch64-unknown-linux-gnu" \
  "Linux journey matrix must include x86_64-unknown-linux-gnu" \
  ".github/workflows/published-release-golden-path.yml" \
  $'            target: aarch64-unknown-linux-gnu\n    steps:\n      - name: Checkout the exact harness' \
  $'            target: aarch64-unknown-linux-gnu\n    exclude:\n          - os: ubuntu-24.04\n            target: x86_64-unknown-linux-gnu\n    steps:\n      - name: Checkout the exact harness'

expect_mutation_failure \
  "linux-journey-job-if-comment-only" "workflow.yml" \
  $'  published-linux-journey:\n    name: ${{ matrix.label }} post-publication journey' \
  $'  published-linux-journey:\n    # if: false\n    name: ${{ matrix.label }} post-publication journey' \
  "" \
  ".github/workflows/published-release-golden-path.yml" \
  "" "" green

expect_selected_archive_failure \
  "post-persist-target-override" \
  $'printf \'%s\' "$target" >"$results/journey-target.txt"\nprintf \'%s\' "$platform_claim" >"$results/journey-platform-claim.txt"' \
  $'printf \'%s\' "$target" >"$results/journey-target.txt"\nprintf \'%s\' "$platform_claim" >"$results/journey-platform-claim.txt"\ntarget="x86_64-unknown-linux-gnu"\nplatform_claim="Linux x86_64"'

expect_download_consumer_clean

expect_download_consumer_failure \
  "post-persist-cli-asset-override" \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nif [[ -n "$mcp_asset" ]]; then\n  printf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nfi' \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nprintf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\ncli_asset="assay-${release_tag}-dummy.tar.gz"'

expect_download_consumer_failure \
  "post-persist-mcp-asset-override" \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nif [[ -n "$mcp_asset" ]]; then\n  printf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nfi' \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nprintf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nmcp_asset="assay-mcp-server-${release_tag}-dummy.tar.gz"'

expect_mutation_failure \
  "post-persist-cli-asset-second-assignment" "driver.sh" \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nif [[ -n "$mcp_asset" ]]; then\n  printf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nfi' \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nprintf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\ncli_asset="assay-${release_tag}-dummy.tar.gz"' \
  "driver must assign cli_asset once per archive shape" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "post-persist-mcp-asset-second-assignment" "driver.sh" \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nif [[ -n "$mcp_asset" ]]; then\n  printf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nfi' \
  $'printf \'%s\' "$cli_asset" >"$results/journey-cli-asset.txt"\nprintf \'%s\' "$mcp_asset" >"$results/journey-mcp-asset.txt"\nmcp_asset="assay-mcp-server-${release_tag}-dummy.tar.gz"' \
  "driver must assign mcp_asset once per archive shape" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "same-bundle-command-commented" "driver.sh" \
  'assay evidence show --format json -- "$bundle"' \
  $'assay evidence show --format json -- conformance/privileged-mcp-action-v0/vectors/ok-001.bundle.tar.gz\n  # assay evidence show --format json -- "$bundle"' \
  "driver must inspect the same bundle it produced exactly once"

expect_mutation_failure \
  "produced-verify-default-v0" "driver.sh" \
  'assay evidence verify-privileged-mcp-action "$bundle" --format json --profile-version v1' \
  'assay evidence verify-privileged-mcp-action "$bundle" --format json' \
  "driver must verify the produced denial-observation bundle with --profile-version v1 exactly once" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "tampered-verify-default-v0" "driver.sh" \
  'assay evidence verify-privileged-mcp-action "$tampered" --format json --profile-version v1' \
  'assay evidence verify-privileged-mcp-action "$tampered" --format json' \
  "driver must verify the tampered denial-observation bundle with --profile-version v1 exactly once" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "produced-bundle-verdict-loosened" "driver.sh" \
  '.schema == "assay.privileged_mcp_action.verify.report.v0" and .bundle_integrity == "pass" and .verdict == "valid"' \
  '.schema == "assay.privileged_mcp_action.verify.report.v0" and .bundle_integrity == "pass"' \
  "driver lost produced bundle valid verdict" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "offline-phase-caller-omitted" "driver.sh" \
  $'(cd "$results" && \\\n  "$PYTHON_BIN" -I "$harness_root/scripts/ci/published_release_offline_phase.py" \\\n    --timeout-seconds 30 \\' \
  $'(cd "$results" && \\\n  echo skipped-offline-phase >/dev/null \\\n    --timeout-seconds 30 \\' \
  "driver must run the offline phase through its reviewed helper" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "unshare-verify-dropped" "driver.sh" \
  '"${offline_assay:-assay}" evidence verify-privileged-mcp-action "$bundle" --profile-version v1 --format json' \
  '"${offline_assay:-assay}" evidence verify-privileged-mcp-action "$bundle" --format json' \
  "driver verifies a produced or tampered bundle without --profile-version v1" \
  "scripts/ci/published-release-golden-path.sh"

expect_offline_helper_noop_green

expect_offline_helper_behavior_failure \
  "offline-isolation-omitted" \
  'return ["unshare", "-rn", *command]' \
  'return list(command)'

expect_offline_helper_behavior_failure \
  "offline-isolation-colon-bypass" \
  'return ["unshare", "-rn", *command]' \
  'return [":", *command]'

expect_offline_helper_behavior_failure \
  "offline-windows-zero-capabilities-removed" \
  'WINDOWS_ZERO_CAPABILITIES: list[str] = []' \
  'WINDOWS_ZERO_CAPABILITIES: list[str] = ["S-1-15-3-1"]'

expect_offline_helper_behavior_failure \
  "offline-windows-accepts-check-loosened" \
  'and listener_accepts == 0' \
  'and (listener_accepts is None or listener_accepts >= 0)'

expect_offline_helper_behavior_failure \
  "offline-windows-eacces-joins-linux-denial" \
  '    errno.ENETDOWN,
}' \
  '    errno.ENETDOWN,
    errno.EACCES,
}'

expect_offline_helper_behavior_failure \
  "offline-windows-link-reparse-admission-removed" \
  'if stat.S_ISLNK(metadata.st_mode) or attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:' \
  'if False:'

expect_offline_helper_behavior_failure \
  "offline-windows-caller-argv0-launched" \
  'canonical_verifier = [expected, *verifier[1:]]' \
  'canonical_verifier = list(verifier)'

expect_windows_launcher_behavior_failure \
  "offline-windows-suspended-image-binding-removed" \
  'verify_suspended_process_image(process, admitted)' \
  'pass  # mutation: suspended image not bound'

expect_windows_proxy_launcher_behavior_failure \
  "windows-proxy-request-not-forwarded" \
  'input_bytes=request,' \
  'input_bytes=None,'

expect_windows_proxy_launcher_noop_green

expect_offline_helper_behavior_failure \
  "offline-windows-temp-base-resolution-removed" \
  'return Path(os.path.realpath(tempfile.gettempdir()))' \
  'return Path(tempfile.gettempdir())'

expect_offline_helper_behavior_failure \
  "offline-isolated-output-ceiling-removed" \
  '    if exit_code == HARNESS_TIMEOUT_EXIT:
        return "timeout"
    if len(stdout) > MAX_CAPTURE_BYTES or len(stderr) > MAX_CAPTURE_BYTES:
        return "unexpected-exit"' \
  '    if exit_code == HARNESS_TIMEOUT_EXIT:
        return "timeout"'

expect_mutation_failure \
  "verifier-commented" "driver.sh" \
  'bash "$harness_root/scripts/ci/release_attestation_enforce.sh"' \
  '# bash "$harness_root/scripts/ci/release_attestation_enforce.sh"' \
  "driver must execute the reviewed attestation verifier exactly once"

expect_mutation_failure \
  "claim-ceiling-overstated" "driver.sh" \
  'the harness is not a shipped release asset' \
  'the harness is a shipped and attested release asset' \
  "driver lost claim ceiling"

expect_mutation_failure \
  "draft-release-accepted" "driver.sh" \
  $'"$JQ_BIN" -e \'.draft == false and .prerelease == false\' "$release_api" >/dev/null \\\n  || fail "release tag is still draft or prerelease"' \
  'echo accepted-unpublished-release >/dev/null' \
  "driver lost stable published release"

expect_mutation_failure \
  "release-carried-verifier" "driver.sh" \
  'bash "$harness_root/scripts/ci/release_attestation_enforce.sh"' \
  'bash "$downloads/release-proof-kit/verify-offline.sh"' \
  "driver must not execute or trust code carried by the release proof kit"

expect_mutation_failure \
  "external-tag-binding-removed" "driver.sh" \
  '"$GH_BIN" api "repos/${REPO}/git/ref/tags/${release_tag}" >"$tag_ref"' \
  '# "$GH_BIN" api "repos/${REPO}/git/ref/tags/${release_tag}" >"$tag_ref"' \
  "external release-tag source binding drifted"

expect_mutation_failure \
  "asset-digest-comparison-inverted" "driver.sh" \
  '[[ "$actual_digest" == "$api_digest" ]] || fail "downloaded asset digest differs: $asset_name"' \
  '[[ "$actual_digest" != "$api_digest" ]] || fail "downloaded asset digest differs: $asset_name"' \
  "downloaded asset digest comparison drifted"

expect_mutation_failure \
  "unsafe-archive-extraction" "driver.sh" \
  'safe_extract "$downloads/$cli_asset" "$cli_extract" 134217728' \
  'tar -xzf "$downloads/$cli_asset" -C "$cli_extract"' \
  "CLI safe-extraction ceiling drifted"

expect_mutation_failure \
  "release-inputs-not-retained" "driver.sh" \
  'downloads="$results/release-assets"' \
  'downloads="$run_root/release-assets"' \
  "release inputs must be retained with the run artifact"

expect_mutation_failure \
  "workflow-run-unbound" "driver.sh" \
  '--bundle-out "$bundle" --run-id "published-release-${workflow_run_id}-${workflow_run_attempt}"' \
  '--bundle-out "$bundle" --run-id published-release-golden-path' \
  "evidence run id is not bound to the workflow invocation"

expect_mutation_failure \
  "tag-peel-type-check-removed" "driver.sh" \
  '[[ "$source_type" == "commit" && "$source_digest" =~ ^[0-9a-f]{40}$ ]]' \
  '[[ "$source_digest" =~ ^[0-9a-f]{40}$ ]]' \
  "release tag must peel to a commit before attestation verification"

expect_mutation_failure \
  "raw-attestations-not-retained" "driver.sh" \
  'OUT_RAW_DIR="$results/attestation-raw"' \
  'OUT_RAW_DIR="$run_root/attestation-raw"' \
  "raw attestation inputs must be retained"

expect_mutation_failure \
  "reviewed-driver-dead-code-decoy" "driver.sh" \
  "$verifier_call" \
  $'if false; then\n      bash "$harness_root/scripts/ci/release_attestation_enforce.sh" \\\n    fi\n    bash "$downloads/verifier.sh" \\' \
  "driver attestation execution block drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "mcp-version-regex-loosened" "driver.sh" \
  '"assay-mcp-server $version"' \
  '"$version"' \
  "exact MCP version execution block drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_proxy_helper_behavior_failure \
  "proxy-provenance-truncated" \
  'append_command_record(results / "commands.ndjson", status, argv)' \
  'append_command_record(results / "commands.ndjson", status, argv[:-2])'

expect_mutation_failure \
  "proxy-python-isolation-removed" "driver.sh" \
  $'"$PYTHON_BIN" -I "$harness_root/scripts/ci/published_release_proxy_phase.py" \\' \
  $'"$PYTHON_BIN" "$harness_root/scripts/ci/published_release_proxy_phase.py" \\' \
  "proxy execution and provenance block drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "workflow-driver-comment-decoy" "workflow.yml" \
  $'      - name: Exercise the attested published release\n        shell: bash\n        env:\n          GH_TOKEN: ${{ github.token }}\n          PUBLISHED_COSIGN_RELEASE: ${{ steps.cosign_pin.outputs.release }}\n          RELEASE_TAG: ${{ inputs.release_tag }}\n          RELEASE_TARGET: ${{ matrix.target }}\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          PUBLISHED_COSIGN="$(command -v cosign)"\n          export PUBLISHED_COSIGN\n'"$workflow_driver_call" \
  $'      - name: Exercise the attested published release\n        shell: bash\n        env:\n          GH_TOKEN: ${{ github.token }}\n          PUBLISHED_COSIGN_RELEASE: ${{ steps.cosign_pin.outputs.release }}\n          RELEASE_TAG: ${{ inputs.release_tag }}\n          RELEASE_TARGET: ${{ matrix.target }}\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          PUBLISHED_COSIGN="$(command -v cosign)"\n          export PUBLISHED_COSIGN\n'"$workflow_driver_decoy" \
  "workflow must execute only the exact reviewed driver invocation" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "signer-binding-removed" "scripts/ci/release_attestation_enforce.sh" \
  '    --signer-workflow "$SIGNER_WORKFLOW"' \
  '    --predicate-type https://slsa.dev/provenance/v1' \
  "attestation verification argv binding drifted" \
  "scripts/ci/release_attestation_enforce.sh"

expect_mutation_failure \
  "raw-attestation-count-disabled" "driver.sh" \
  'if len(attestations) != archive_count or any(path.stat().st_size == 0 for path in attestations):' \
  'if False:' \
  "retained trust-input count enforcement drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "source-digest-binding-removed" "scripts/ci/release_attestation_enforce.sh" \
  '    --source-digest "$SOURCE_DIGEST"' \
  '    --source-ref refs/heads/main' \
  "attestation verification argv binding drifted" \
  "scripts/ci/release_attestation_enforce.sh"

expect_mutation_failure \
  "local-subject-binding-loosened" "scripts/ci/release_attestation_enforce.sh" \
  'any(.[]; any((.verificationResult.statement.subject // [])[]?; .digest.sha256? == $digest))' \
  'any(.[]; (.verificationResult.statement.subject // [] | length) > 0)' \
  "attestation local-subject digest execution block drifted" \
  "scripts/ci/release_attestation_enforce.sh"

expect_proxy_helper_behavior_failure \
  "proxy-execution-diverges-from-record" \
  $'            process = subprocess.Popen(\n                argv,' \
  $'            process = subprocess.Popen(\n                argv[:-2],'

expect_proxy_helper_behavior_failure \
  "proxy-exit-status-diverges" \
  'append_command_record(results / "commands.ndjson", status, argv)' \
  'append_command_record(results / "commands.ndjson", 0, argv)'

expect_proxy_helper_behavior_failure \
  "proxy-executes-twice" \
  '            process = subprocess.Popen(' \
  $'            subprocess.Popen(argv, env=child_environment()).wait()\n            process = subprocess.Popen('

expect_proxy_helper_behavior_failure \
  "proxy-shell-interpretation-enabled" \
  $'            process = subprocess.Popen(\n                argv,' \
  $'            process = subprocess.Popen(\n                " ".join(argv),\n                shell=True,'

expect_proxy_helper_behavior_failure \
  "github-token-added-to-child-environment" \
  '("HOME", "PATH", "LANG", "LC_ALL", "TZ")' \
  '("HOME", "PATH", "LANG", "LC_ALL", "TZ", "GITHUB_TOKEN")'

expect_proxy_helper_behavior_failure \
  "proxy-timeout-kills-only-parent" \
  '                stop_process_group(process)' \
  '                process.kill(); process.wait()'

expect_proxy_helper_behavior_failure \
  "windows-proxy-job-cleanup-not-required" \
  '            and result.get("job_closed") is True' \
  '            and True'

expect_mutation_failure \
  "proxy-block-unreachable" "driver.sh" \
  'proxy_status=0' $'if false; then\nproxy_status=0' \
  "proxy execution and provenance block drifted" \
  "scripts/ci/published-release-golden-path.sh" \
  'bundle="$results/produced.bundle.tar.gz"' \
  $'fi\nbundle="$results/produced.bundle.tar.gz"'

expect_mutation_failure \
  "proxy-block-unreachable-subshell" "driver.sh" \
  'proxy_status=0' $'false && (\nproxy_status=0' \
  "proxy execution and provenance block drifted" \
  "scripts/ci/published-release-golden-path.sh" \
  'bundle="$results/produced.bundle.tar.gz"' \
  $')\nbundle="$results/produced.bundle.tar.gz"'

expect_mutation_failure \
  "alternate-proxy-path" "driver.sh" \
  'bundle="$results/produced.bundle.tar.gz"' \
  $'assay-mcp-server proxy-enforce --upstream-command "$PYTHON_BIN"\nbundle="$results/produced.bundle.tar.gz"' \
  "driver MCP binary invocation surface drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "split-token-alternate-proxy-path" "driver.sh" \
  'bundle="$results/produced.bundle.tar.gz"' \
  $'verb="$(printf \'%s%s\' proxy -enforce)"\n"$install_root/bin/assay-mcp-server" "$verb"\nbundle="$results/produced.bundle.tar.gz"' \
  "driver MCP binary invocation surface drifted" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "combined-dead-helper-and-truncated-alternate" "driver.sh" \
  'proxy_status=0' $'false && (\nproxy_status=0' \
  "proxy execution and provenance block drifted" \
  "scripts/ci/published-release-golden-path.sh" \
  'bundle="$results/produced.bundle.tar.gz"' \
  $')\nverb="$(printf \'%s%s\' proxy -enforce)"\n"$install_root/bin/assay-mcp-server" "$verb"\nrecord_command "proxy-enforce" 0 "$install_root/bin/assay-mcp-server"\nbundle="$results/produced.bundle.tar.gz"'

expect_mutation_failure \
  "inventory-executable-flag-removed" "manifest.json" \
  '"executable": true' \
  '"executable": false' \
  "harness executable surface drifted"

expect_mutation_failure \
  "extra-verify-without-profile-version" "driver.sh" \
  'cmp -s "$results/verify.json" "$results/verify-offline.json"' \
  $'cmp -s "$results/verify.json" "$results/verify-offline.json"\n  assay evidence verify-privileged-mcp-action "$bundle" --format json' \
  "driver verifies a produced or tampered bundle without --profile-version v1" \
  "scripts/ci/published-release-golden-path.sh"

# Same reported bypass against the old (driver-only) guard and the new example pairing guard.
# The mutant is the shipping denied-bundle verify line with PROFILE_VERSION_V1 removed — not a
# copied command literal.
expect_example_bypass_old_and_new_guard() {
  local case_root="$scratch/example-denied-verify-default-v0"
  local old_exit new_exit expected
  mkdir -p "$case_root"
  expected="$(
    python3 - "$CHECKER" "$EXAMPLE_RUN" "$case_root/run.sh" <<'PY'
import importlib.util, pathlib, sys

spec = importlib.util.spec_from_file_location("checker", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
shipping = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
line = mod.shipping_denied_verify_source_line(shipping)
if mod.PROFILE_VERSION_V1 not in line:
    raise SystemExit("shipping denied-bundle verify is not the paired constant")
pathlib.Path(sys.argv[3]).write_text(mod.seed_denied_verify_bypass(shipping), encoding="utf-8")
print(mod.EXAMPLE_DENIED_VERIFY_PAIRED)
PY
  )" || fail "could not seed the example pairing bypass from the shipping constant"

  if python3 - "$CHECKER" "$WORKFLOW" "$RELEASE_WORKFLOW" "$DRIVER" "$MANIFEST" "$ROOT" <<'PY'
import importlib.util, pathlib, sys

spec = importlib.util.spec_from_file_location("checker", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
problems = mod.validate_contract(*map(pathlib.Path, sys.argv[2:7]))
raise SystemExit(1 if problems else 0)
PY
  then
    old_exit=0
  else
    old_exit=$?
    fail "old guard rejected the example bypass (exit $old_exit)"
  fi

  if python3 "$CHECKER" \
      --workflow "$WORKFLOW" \
      --release-workflow "$RELEASE_WORKFLOW" \
      --driver "$DRIVER" \
      --manifest "$MANIFEST" \
      --source-root "$ROOT" \
      --example-run "$case_root/run.sh" >"$case_root/output" 2>&1; then
    new_exit=0
    fail "new guard stayed green on the example bypass"
  else
    new_exit=$?
  fi
  grep -F "$expected" "$case_root/output" >/dev/null \
    || fail "new guard missed shipping pairing constant: $expected"
  echo "example bypass old_guard_exit=$old_exit new_guard_exit=$new_exit"
}

expect_example_matrix_forward_mutation() {
  local case_root="$scratch/example-matrix-drops-verify-args"
  local expected
  mkdir -p "$case_root"
  expected="$(
    python3 - "$CHECKER" "$EXAMPLE_RUN" "$case_root/run.sh" <<'PY'
import importlib.util, pathlib, sys

spec = importlib.util.spec_from_file_location("checker", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
shipping = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
anchors = [
    line
    for line in shipping.splitlines()
    if mod.VERIFY_PRIVILEGED in line and '"$bundle"' in line
]
if len(anchors) != 1 or '"$@"' not in anchors[0]:
    raise SystemExit("shipping matrix verify is not the forwarded constant")
pathlib.Path(sys.argv[3]).write_text(
    shipping.replace(anchors[0], anchors[0].replace('"$@"', "", 1), 1),
    encoding="utf-8",
)
print(mod.EXAMPLE_MATRIX_FORWARDS_ARGS)
PY
  )" || fail "could not seed the example matrix-forward mutant from the shipping constant"
  if python3 "$CHECKER" \
      --workflow "$WORKFLOW" \
      --release-workflow "$RELEASE_WORKFLOW" \
      --driver "$DRIVER" \
      --manifest "$MANIFEST" \
      --source-root "$ROOT" \
      --example-run "$case_root/run.sh" >"$case_root/output" 2>&1; then
    fail "matrix-forward mutation stayed green"
  fi
  grep -F "$expected" "$case_root/output" >/dev/null \
    || fail "matrix-forward mutation missed shipping guard constant: $expected"
}

# Execute the driver's constructor preflight. The Darwin arm must not run unshare.
# On e79a8139 the preflight is unconditional, so this invocation is red.
expect_darwin_constructor_never_unshare() {
  local case_root="$scratch/darwin-constructor-preflight"
  local bindir="$case_root/bin"
  mkdir -p "$bindir" "$case_root/harness/scripts/ci"
  cp "$ROOT/scripts/ci/published_release_offline_windows.py" \
    "$case_root/harness/scripts/ci/published_release_offline_windows.py"
  cat >"$bindir/unshare" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >> "${case_root}/unshare.log"
exit 0
EOF
  chmod 755 "$bindir/unshare"
  python3 - "$DRIVER" "$case_root/preflight.sh" <<'PY'
import pathlib, sys
driver_path, out_path = sys.argv[1:]
text = pathlib.Path(driver_path).read_text(encoding="utf-8")
lines = text.splitlines()
marker = "preflight_offline_constructor() {"
start = next((index for index, line in enumerate(lines) if line.strip() == marker), None)
if start is None:
    begin = text.index("if ! unshare -rn true")
    end = text.index("\noffline_status=0")
    body = text[begin:end]
    trailer = ""
else:
    body_lines = [lines[start]]
    for line in lines[start + 1:]:
        body_lines.append(line)
        if line == "}":
            break
    else:
        raise SystemExit("preflight_offline_constructor never closed")
    body = "\n".join(body_lines) + "\n"
    trailer = "preflight_offline_constructor\n"
script = """#!/bin/bash
set -euo pipefail
fail() {
  echo "FAIL: $*" >&2
  exit 1
}
target="$TARGET"
harness_root="$HARNESS_ROOT"
""" + body + trailer
pathlib.Path(out_path).write_text(script, encoding="utf-8")
PY
  run_constructor_preflight() {
    local requested="$1"
    local status=0
    : >"$case_root/unshare.log"
    env -i \
      PATH="$bindir:/usr/bin:/bin" \
      TARGET="$requested" \
      HARNESS_ROOT="$case_root/harness" \
      /bin/bash "$case_root/preflight.sh" \
      >"$case_root/stdout" 2>"$case_root/stderr" || status=$?
    printf '%s\n' "$status"
  }
  local status
  status="$(run_constructor_preflight aarch64-apple-darwin)"
  if [[ -s "$case_root/unshare.log" ]]; then
    fail "Darwin constructor preflight invoked unshare: $(tr '\n' ' ' <"$case_root/unshare.log")"
  fi
  if [[ -x /usr/bin/sandbox-exec && "$status" -ne 0 ]]; then
    fail "Darwin constructor preflight was refused: $(tr '\n' ' ' <"$case_root/stderr")"
  fi
  status="$(run_constructor_preflight x86_64-unknown-linux-gnu)"
  if [[ ! -s "$case_root/unshare.log" ]]; then
    fail "Linux constructor preflight did not invoke unshare"
  fi
  [[ "$status" -eq 0 ]] || fail "Linux constructor preflight failed: $(tr '\n' ' ' <"$case_root/stderr")"
  status="$(run_constructor_preflight x86_64-pc-windows-msvc)"
  if [[ -s "$case_root/unshare.log" ]]; then
    fail "Windows constructor preflight invoked unshare: $(tr '\n' ' ' <"$case_root/unshare.log")"
  fi
  [[ "$status" -eq 0 ]] \
    || fail "Windows constructor preflight was refused: $(tr '\n' ' ' <"$case_root/stderr")"
  echo "ok: Darwin and Windows constructor preflights do not invoke unshare"
}

run_target_gate() {
  local name="$1" host_os="$2" host_machine="$3" translated="$4" requested="$5" arm64_mode="$6"
  local case_root="$scratch/$name"
  local bindir="$case_root/bin"
  mkdir -p "$bindir"
  cat >"$bindir/uname" <<EOF
#!/bin/sh
case "\$1" in
  -m) printf '%s\n' '${host_machine}' ;;
  -s) printf '%s\n' '${host_os}' ;;
  *) exit 1 ;;
esac
EOF
  chmod 755 "$bindir/uname"
  write_target_gate_sysctl "$bindir/sysctl" "$translated" "$arm64_mode"
  # Absent GH_BIN stops a gate that accepted the host at the next check,
  # before archive selection. A translation refusal never reaches it.
  env -i \
    PATH="$bindir:/usr/bin:/bin" \
    SYSCTL_BIN="$bindir/sysctl" \
    GH_BIN="$bindir/absent-gh" \
    /bin/bash "$DRIVER" \
      --release-tag v0.0.0 \
      --harness-sha aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
      --workflow-run-id 1 \
      --workflow-run-attempt 1 \
      --run-root "$case_root/run" \
      --target "$requested" \
      >"$case_root/stdout" 2>"$case_root/stderr" || true
}

expect_target_gate_refuses() {
  local name="$1" host_os="$2" host_machine="$3" translated="$4" requested="$5" expected="$6"
  local arm64_mode="${7:-}"
  local case_root="$scratch/$name"
  if [[ -z "$arm64_mode" ]]; then
    if [[ "$host_machine" == arm64 ]]; then
      arm64_mode=1
    else
      arm64_mode=unknown
    fi
  fi
  run_target_gate "$name" "$host_os" "$host_machine" "$translated" "$requested" "$arm64_mode"
  if [[ -e "$case_root/run/results/journey-cli-asset.txt" || -e "$case_root/run/install" ]]; then
    fail "$name continued past the target gate"
  fi
  grep -F "$expected" "$case_root/stderr" >/dev/null \
    || fail "$name missed refusal: $expected (stderr=$(tr '\n' ' ' <"$case_root/stderr"))"
  echo "ok: target gate red $name"
}

expect_target_gate_native() {
  local name="$1" host_os="$2" host_machine="$3" translated="$4" requested="$5" arm64_mode="$6"
  local case_root="$scratch/$name"
  run_target_gate "$name" "$host_os" "$host_machine" "$translated" "$requested" "$arm64_mode"
  if [[ -e "$case_root/run/results/journey-cli-asset.txt" || -e "$case_root/run/install" ]]; then
    fail "$name continued into archive selection"
  fi
  grep -F "missing required command:" "$case_root/stderr" >/dev/null \
    || fail "$name was not accepted as native (stderr=$(tr '\n' ' ' <"$case_root/stderr"))"
  if grep -F "sysctl.proc_translated is unreadable" "$case_root/stderr" >/dev/null \
    || grep -F "refusing Rosetta-translated process" "$case_root/stderr" >/dev/null \
    || grep -F "does not match host architecture" "$case_root/stderr" >/dev/null \
    || grep -F "hw.optional.arm64 is unreadable" "$case_root/stderr" >/dev/null \
    || grep -F "unexpected Darwin host architecture" "$case_root/stderr" >/dev/null; then
    fail "$name was not accepted as native (stderr=$(tr '\n' ' ' <"$case_root/stderr"))"
  fi
  echo "ok: target gate native $name"
}

expect_darwin_download_skips_mcp_archive() {
  local case_root="$scratch/darwin-download-cli-only"
  local downloaded
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  run_selected_archive_probe "$case_root/driver.sh" arm64 aarch64-apple-darwin "$case_root" Darwin 0
  downloaded="$(cat "$case_root/observed-downloaded-assets.txt")"
  [[ "$downloaded" == *"assay-v0.0.0-aarch64-apple-darwin.tar.gz"* ]] \
    || fail "Darwin journey did not download the CLI archive: $downloaded"
  [[ "$downloaded" != *assay-mcp-server* ]] \
    || fail "Darwin journey downloaded an MCP archive: $downloaded"
  [[ ! -s "$case_root/sha256sum.log" ]] \
    || fail "Darwin journey invoked sha256sum: $(cat "$case_root/sha256sum.log")"
  if grep -F "mapfile" "$case_root/probe-stderr.txt" >/dev/null; then
    fail "Darwin journey executed mapfile"
  fi
  echo "ok: Darwin download is the CLI archive only"
}

expect_darwin_checksum_mismatch_refuses() {
  local case_root="$scratch/darwin-checksum-mismatch"
  mkdir -p "$case_root"
  cp "$DRIVER" "$case_root/driver.sh"
  run_selected_archive_probe "$case_root/driver.sh" arm64 aarch64-apple-darwin "$case_root" Darwin 0 \
    0000000000000000000000000000000000000000000000000000000000000000
  grep -F "verified CLI archive sha256 does not match the checksum consumer" \
    "$case_root/probe-stderr.txt" >/dev/null \
    || fail "checksum mismatch was not a refusal (stderr=$(tr '\n' ' ' <"$case_root/probe-stderr.txt"))"
  if [[ -e "$case_root/observed-downloaded-assets.txt" ]]; then
    fail "checksum mismatch still recorded a download"
  fi
  echo "ok: Darwin checksum mismatch is red"
}


expect_target_gate_refuses \
  "rosetta-translated" Darwin arm64 1 aarch64-apple-darwin \
  "refusing Rosetta-translated process"
# Real Rosetta, as measured under arch -x86_64: uname is x86_64, the CPU
# advertises hw.optional.arm64=1, and proc_translated=1. rosetta-translated
# uses uname arm64; intel-translated takes the unknown-OID path. An early
# return for apple+x86_64 would miss both and accept this shape.
expect_target_gate_refuses \
  "rosetta-x86_64" Darwin x86_64 1 x86_64-apple-darwin \
  "refusing Rosetta-translated process" 1
expect_target_gate_refuses \
  "os-mismatch" Linux x86_64 0 aarch64-apple-darwin \
  "does not match host architecture"
expect_target_gate_refuses \
  "arch-mismatch" Darwin arm64 0 x86_64-apple-darwin \
  "does not match host architecture"
expect_target_gate_native \
  "apple-native" Darwin arm64 0 aarch64-apple-darwin 1
expect_target_gate_refuses \
  "apple-proc-translated-unreadable" Darwin arm64 unknown aarch64-apple-darwin \
  "sysctl.proc_translated is unreadable" 1
expect_target_gate_refuses \
  "intel-translated" Darwin x86_64 1 x86_64-apple-darwin \
  "refusing Rosetta-translated process" unknown
expect_target_gate_native \
  "intel-unknown-oid" Darwin x86_64 unknown x86_64-apple-darwin unknown
# The Intel report names the queried OID. unknown oid 'hw.foo' is not
# "sysctl.proc_translated is absent".
expect_target_gate_refuses \
  "proc-translated-foreign-oid" Darwin x86_64 foreign x86_64-apple-darwin \
  "sysctl.proc_translated is unreadable" unknown
expect_target_gate_native \
  "intel-arm64-optional-zero" Darwin x86_64 unknown x86_64-apple-darwin 0
expect_target_gate_refuses \
  "apple-arm64-oid-unreadable" Darwin arm64 0 aarch64-apple-darwin \
  "hw.optional.arm64 is unreadable" unknown
expect_target_gate_refuses \
  "darwin-arm64-optional-zero" Darwin arm64 0 aarch64-apple-darwin \
  "unexpected Darwin host architecture" 0
expect_darwin_download_skips_mcp_archive
expect_darwin_checksum_mismatch_refuses
expect_darwin_constructor_never_unshare

expect_mutation_failure \
  "darwin-mapfile" "driver.sh" \
  'done < <(find "$cli_extract" -type f -name "$mcp_name")' \
  'mapfile -t mcp_candidates < <(find "$cli_extract" -type f -name "$mcp_name")' \
  "driver must not use mapfile; Darwin bash is 3.2" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "darwin-sha256sum" "driver.sh" \
  'sha256_file() {' \
  'sha256_file() { sha256sum "$1";' \
  "driver must hash with Python, not sha256sum" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "darwin-preflight-invokes-unshare" "driver.sh" \
  "/usr/bin/sandbox-exec -p '(version 1)(allow default)' true" \
  "/usr/bin/sandbox-exec -p '(version 1)(allow default)' true; unshare -rn true" \
  "Darwin offline constructor must not invoke unshare" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "darwin-job-if-false" "workflow.yml" \
  $'  published-darwin-journey:\n    name: ${{ matrix.label }} post-publication journey' \
  $'  published-darwin-journey:\n    if: false\n    name: ${{ matrix.label }} post-publication journey' \
  "Darwin journey job must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-exercise-if-false" "workflow.yml" \
  $'      - name: Exercise the attested published Darwin release\n        shell: bash' \
  $'      - name: Exercise the attested published Darwin release\n        if: false\n        shell: bash' \
  "Darwin journey exercise step must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-points-at-opening" "workflow.yml" \
  $'      - name: Exercise the attested published Darwin release\n        shell: bash\n        env:\n          GH_TOKEN: ${{ github.token }}\n          PUBLISHED_COSIGN_RELEASE: ${{ steps.cosign_pin.outputs.release }}\n          RELEASE_TAG: ${{ inputs.release_tag }}\n          RELEASE_TARGET: ${{ matrix.target }}\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          PUBLISHED_COSIGN="$(command -v cosign)"\n          export PUBLISHED_COSIGN\n          bash scripts/ci/published-release-golden-path.sh \\\n            --release-tag "$RELEASE_TAG" \\\n            --target "$RELEASE_TARGET" \\\n            --harness-sha "$GITHUB_SHA" \\\n            --workflow-run-id "$GITHUB_RUN_ID" \\\n            --workflow-run-attempt "$GITHUB_RUN_ATTEMPT" \\\n            --run-root "$RUN_ROOT" \\\n            --verified-cli-dir "${RUNNER_TEMP}/verified-cli-incoming"' \
  $'      - name: Exercise the attested published Darwin release\n        shell: bash\n        env:\n          GH_TOKEN: ${{ github.token }}\n          PUBLISHED_COSIGN_RELEASE: ${{ steps.cosign_pin.outputs.release }}\n          RELEASE_TAG: ${{ inputs.release_tag }}\n          RELEASE_TARGET: ${{ matrix.target }}\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          PUBLISHED_COSIGN="$(command -v cosign)"\n          export PUBLISHED_COSIGN\n          bash scripts/ci/published-release-platform-opening.sh \\\n            --release-tag "$RELEASE_TAG" \\\n            --target "$RELEASE_TARGET" \\\n            --harness-sha "$GITHUB_SHA" \\\n            --workflow-run-id "$GITHUB_RUN_ID" \\\n            --workflow-run-attempt "$GITHUB_RUN_ATTEMPT" \\\n            --run-root "$RUN_ROOT" \\\n            --verified-cli-dir "${RUNNER_TEMP}/verified-cli-incoming"' \
  "Darwin journey must not point at the opening script" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-drops-arm64" "workflow.yml" \
  $'          - os: macos-26\n            label: macOS arm64\n            target: aarch64-apple-darwin' \
  $'          - os: macos-26\n            label: macOS arm64' \
  "Darwin journey matrix must include macos-26 and macos-26-intel" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-drops-intel" "workflow.yml" \
  "            target: x86_64-apple-darwin" \
  "            target: aarch64-apple-darwin" \
  "Darwin journey matrix must include macos-26 and macos-26-intel" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-exclude" "workflow.yml" \
  $'  published-darwin-journey:\n    name: ${{ matrix.label }} post-publication journey\n    needs: published-checksum-consumer\n    runs-on: ${{ matrix.os }}\n    timeout-minutes: 45\n    strategy:\n      fail-fast: false\n      matrix:\n        include:' \
  $'  published-darwin-journey:\n    name: ${{ matrix.label }} post-publication journey\n    needs: published-checksum-consumer\n    runs-on: ${{ matrix.os }}\n    timeout-minutes: 45\n    strategy:\n      fail-fast: false\n      matrix:\n        exclude:\n          - os: macos-26-intel\n        include:' \
  "Darwin journey matrix must not hide a row under exclude" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "darwin-job-if-comment-only" "workflow.yml" \
  $'  published-darwin-journey:\n    name: ${{ matrix.label }} post-publication journey' \
  $'  published-darwin-journey:\n    # if: false\n    name: ${{ matrix.label }} post-publication journey' \
  "" \
  ".github/workflows/published-release-golden-path.yml" \
  "" "" green

expect_mutation_failure \
  "windows-job-if-false" "workflow.yml" \
  $'  published-windows-journey:\n    name: Windows x86_64 post-publication journey' \
  $'  published-windows-journey:\n    if: false\n    name: Windows x86_64 post-publication journey' \
  "Windows journey job must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "windows-exercise-if-false" "workflow.yml" \
  $'      - name: Exercise the attested published Windows release\n        shell: bash' \
  $'      - name: Exercise the attested published Windows release\n        if: false\n        shell: bash' \
  "Windows journey exercise step must not be conditional" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "python-resolution-removed" "driver.sh" \
  'PYTHON_BIN="$(resolve_required_command "$PYTHON_BIN")"' \
  'PYTHON_BIN="$PYTHON_BIN"' \
  "driver must resolve PYTHON_BIN to one admitted executable path" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "windows-verified-archive-upload-removed" "workflow.yml" \
  $'      - name: Retain the checksum-verified Windows CLI archive\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: published-verified-windows-cli-${{ inputs.release_tag }}-${{ github.sha }}\n          path: ${{ runner.temp }}/verified-windows-cli/\n          if-no-files-found: error\n          retention-days: 30\n' \
  "" \
  "checksum consumer must retain the verified Windows CLI archive" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "windows-driver-moved-outside-exercise-step" "workflow.yml" \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          bash scripts/ci/published-release-golden-path.sh \\' \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          echo "Windows driver moved outside its reviewed step" \\' \
  "Windows journey exercise step lost the golden-path driver" \
  ".github/workflows/published-release-golden-path.yml" \
  "          printf '%s\\n' \"\$CERTIFICATE_IDENTITY\" >\"\$verified_windows/certificate-identity.txt\"" \
  "          printf '%s\\n' \"\$CERTIFICATE_IDENTITY\" >\"\$verified_windows/certificate-identity.txt\"
          bash scripts/ci/published-release-golden-path.sh \\"

expect_mutation_failure \
  "windows-points-at-opening" "workflow.yml" \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          bash scripts/ci/published-release-golden-path.sh \\' \
  $'          RELEASE_TARGET: x86_64-pc-windows-msvc\n          RUN_ROOT: ${{ runner.temp }}/assay-published-release-golden-path\n        run: |\n          set -euo pipefail\n          bash scripts/ci/published-release-platform-opening.sh \\' \
  "Windows full journey must not point at the opening script" \
  ".github/workflows/published-release-golden-path.yml"

expect_mutation_failure \
  "windows-byte-compare-removed" "driver.sh" \
  'cmp -s "$results/verify.json" "$results/verify-offline.json"' \
  'true # mutation: byte comparison removed' \
  "driver must verify that offline verification output matches connected verification" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "windows-claim-before-byte-compare" "driver.sh" \
  'cmp -s "$results/verify.json" "$results/verify-offline.json"' \
  'true # mutation: byte comparison delayed' \
  "Windows claim ceiling must be copied only after byte comparison" \
  "scripts/ci/published-release-golden-path.sh" \
  'run_published_release_extra_request_cases' \
  $'cmp -s "$results/verify.json" "$results/verify-offline.json"\nrun_published_release_extra_request_cases'

expect_mutation_failure \
  "windows-offline-cleanup-receipt-removed" "driver.sh" \
  '"verify-offline.json", "offline-operations.ndjson", "offline-cleanup.json",' \
  '"verify-offline.json", "offline-operations.ndjson",' \
  "Windows journey no longer retains required artifact: offline-cleanup.json" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "windows-job-if-comment-only" "workflow.yml" \
  $'  published-windows-journey:\n    name: Windows x86_64 post-publication journey' \
  $'  published-windows-journey:\n    # if: false\n    name: Windows x86_64 post-publication journey' \
  "" \
  ".github/workflows/published-release-golden-path.yml" \
  "" "" green

expect_example_bypass_old_and_new_guard
expect_example_matrix_forward_mutation

expect_mutation_failure \
  "installer-sidephase-noop" "driver.sh" \
  '"$PYTHON_BIN" -I "$harness_root/scripts/ci/published_release_installer.py"' \
  'true # "$PYTHON_BIN" -I "$harness_root/scripts/ci/published_release_installer.py"' \
  "Unix installer must directly produce the shared journey CLI" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "installer-capture-not-retained" "driver.sh" \
  'installer/default/executed-install.sh' \
  'installer/default/absent.sh' \
  "installer journey lost required boundary" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "default-profile-unexpected-success" "driver.sh" \
  'run_capture "verify-incompatible-default-profile" 2' \
  'run_capture "verify-incompatible-default-profile" 0' \
  "produced denial default-v0 control must explicitly refuse" \
  "scripts/ci/published-release-golden-path.sh"

expect_mutation_failure \
  "cosign-pin-step-inert" "workflow.yml" \
  $'          persist-credentials: false\n\n      - name: Read native cosign release\n        id: cosign_pin\n        shell: bash\n        run: |\n          set -euo pipefail\n          pin="$(python3 scripts/ci/cosign_release_pin.py)"' \
  $'          persist-credentials: false\n\n      - name: Read native cosign release\n        id: cosign_pin\n        shell: bash\n        run: |\n          set -euo pipefail\n          pin="$(echo v0.0.0)"' \
  "native cosign pin reader must execute exactly" \
  ".github/workflows/published-release-golden-path.yml"

for flag in --documented-route --windows-copy-before --windows-copy-after; do
  expect_mutation_failure \
    "route-${flag#--}-removed" "driver.sh" \
    '"$PYTHON_BIN" -I "$harness_root/scripts/ci/published_release_proxy_phase.py" '"$flag" \
    'true # removed route call' \
    "documented route/continuity callsite drifted: $flag" \
    "scripts/ci/published-release-golden-path.sh"
done

echo "ok: published-release golden-path contract"

python3 "$ROOT/scripts/ci/test_published_release_installer.py"
python3 "$ROOT/scripts/ci/test_golden_path_contract_cleanup.py"
