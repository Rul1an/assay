#!/usr/bin/env bash
set -euo pipefail

POLICY_PATH="${POLICY_PATH:-schemas/soak_readiness_policy_v1.json}"
READINESS_PATH=""

usage() {
  echo "Usage: $0 --readiness <path/to/nightly_readiness.json> [--policy <path>]"
  exit 2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --readiness) READINESS_PATH="$2"; shift 2 ;;
    --policy) POLICY_PATH="$2"; shift 2 ;;
    -h|--help) usage ;;
    *) echo "Unknown arg: $1"; usage ;;
  esac
done

if [[ -z "${READINESS_PATH}" ]]; then
  echo "Measurement error: missing --readiness"
  exit 2
fi

if [[ ! -f "${POLICY_PATH}" ]]; then
  echo "Measurement error: policy not found: ${POLICY_PATH}"
  exit 2
fi

if [[ ! -f "${READINESS_PATH}" ]]; then
  echo "Measurement error: readiness not found: ${READINESS_PATH}"
  exit 2
fi

exec python3 "$(dirname "$0")/adr025_readiness.py" enforce "$POLICY_PATH" "$READINESS_PATH"
