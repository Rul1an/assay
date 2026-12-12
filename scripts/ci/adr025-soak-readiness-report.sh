#!/usr/bin/env bash
set -euo pipefail
exec python3 "$(dirname "$0")/adr025_readiness.py" build "$@"
