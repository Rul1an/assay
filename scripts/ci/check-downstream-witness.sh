#!/usr/bin/env bash
# Type-check one external consumer against this tree. Its dependency requirement
# represents a public API contract, independent of the current Assay dependency.
#
# The checked-in fixture is never modified. Each run copies it into a run-owned directory, resolves
# a lockfile there, and keeps the resolution, duplicate report and check log on success and on
# failure. Set ASSAY_DOWNSTREAM_WITNESS_OUT to an empty or absent directory to choose where; the
# default is a fresh mktemp directory. CARGO_TARGET_DIR is honoured.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
dependency="${1:-}"
case "$dependency" in
  jsonschema)
    crate=assay-core
    expected_pin='jsonschema = { version = "=0.55.1", default-features = false }'
    ;;
  jsonwebtoken)
    crate=assay-mcp-server
    expected_pin='jsonwebtoken = { version = "11", default-features = false }'
    ;;
  *) echo "usage: $0 jsonschema|jsonwebtoken" >&2; exit 2 ;;
esac
fixture="$ROOT/tests/downstream/$dependency-public-type"
fixture_path_line="$crate = { path = \"../../../crates/$crate\" }"

grep -qxF -- "$expected_pin" "$fixture/Cargo.toml" || {
  echo "fixture no longer pins the published $dependency type: expected '$expected_pin'" >&2
  exit 2
}
grep -qxF -- "$fixture_path_line" "$fixture/Cargo.toml" || {
  echo "fixture $crate path line changed; expected '$fixture_path_line'" >&2
  exit 2
}

run_dir="${ASSAY_DOWNSTREAM_WITNESS_OUT:-}"
if [ -z "$run_dir" ]; then
  run_dir="$(mktemp -d "${TMPDIR:-/tmp}/assay-downstream-witness.XXXXXX")"
elif [ -e "$run_dir" ] && [ -n "$(ls -A "$run_dir")" ]; then
  echo "run directory is not empty: $run_dir" >&2
  exit 2
fi
mkdir -p "$run_dir/witness/src"
cp "$fixture/src/main.rs" "$run_dir/witness/src/main.rs"
while IFS= read -r line; do
  if [ "$line" = "$fixture_path_line" ]; then
    printf '%s = { path = "%s" }\n' "$crate" "$ROOT/crates/$crate"
  else
    printf '%s\n' "$line"
  fi
done < "$fixture/Cargo.toml" > "$run_dir/witness/Cargo.toml"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target/downstream-witness}"
cd "$run_dir/witness"

# Deliberate resolution, retained, then a locked check against exactly what was resolved.
set +e
cargo generate-lockfile >"$run_dir/resolve.log" 2>&1
resolve_status=$?
check_status=99
if [ "$resolve_status" -eq 0 ]; then
  cargo tree --locked -e normal --duplicates >"$run_dir/duplicates.txt" 2>&1
  cargo check --locked >"$run_dir/check.log" 2>&1
  check_status=$?
fi
set -e

printf 'resolve_exit=%s\ncheck_exit=%s\n' "$resolve_status" "$check_status" >"$run_dir/status"
echo "downstream $dependency witness: resolve_exit=$resolve_status check_exit=$check_status (retained in $run_dir)"
if [ "$resolve_status" -ne 0 ]; then
  tail -n 40 "$run_dir/resolve.log" >&2
  exit "$resolve_status"
fi
if [ "$check_status" -ne 0 ]; then
  tail -n 60 "$run_dir/check.log" >&2
fi
exit "$check_status"
