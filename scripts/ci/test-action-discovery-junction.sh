#!/usr/bin/env bash
# #2778: pin + published nested sandbox recipe + required default-discovery journey.
# Recipe source: scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd
# Producer: scripts/ci/produce-default-discovery-sandbox-evidence.sh (owned; workflow invokes exactly)
# Pin authority: scripts/ci/read-assay-action-pin.sh (no second hardcoded peel).
# Mutations run only under mktemp; caller workflow/script bytes stay unchanged.
set -euo pipefail

case "${1:-}" in
  ""|--contract-only|--live-only) ;;
  *) echo "usage: $0 [--contract-only|--live-only]" >&2; exit 2 ;;
esac
[[ "$#" -le 1 ]] || exit 2

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FIXTURE="${ROOT}/scripts/ci/fixtures/assay-action-pin/action.yml"
PROVENANCE="${ROOT}/scripts/ci/fixtures/assay-action-pin/PROVENANCE"
RECIPE="${ROOT}/scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd"
WORKFLOW="${ASSAY_JUNCTION_WORKFLOW:-${ROOT}/.github/workflows/action-v2-test.yml}"
PRODUCER_SH="${ASSAY_JUNCTION_PRODUCER:-${ROOT}/scripts/ci/produce-default-discovery-sandbox-evidence.sh}"
DOC="${ROOT}/docs/guides/github-action.md"
READER="${ROOT}/scripts/ci/read-assay-action-pin.sh"

EXPECTED_PRODUCER_RUN='bash scripts/ci/produce-default-discovery-sandbox-evidence.sh'

die() { echo "action-discovery-junction: $*" >&2; exit 1; }
ok() { echo "ok    $*"; }

# Outer-owned temps for fixture discover (and probes). Full-suite SCRATCH trap must chain this.
JUNCTION_TEMPS=()
register_junction_temp() { JUNCTION_TEMPS+=("$1"); }
cleanup_junction_temps() {
  local p
  for p in "${JUNCTION_TEMPS[@]:-}"; do
    rm -rf "${p}"
  done
  JUNCTION_TEMPS=()
}
trap cleanup_junction_temps EXIT

allocate_python_scratch() {
  local _out_var="$1"
  local _prefix="$2"
  local _parent="${3:-${TMPDIR:-/tmp}}"
  local _d
  _d="$(mktemp -d "${_parent}/${_prefix}.XXXXXX" 2>/dev/null)" || return 1
  [[ -n "${_d}" && -d "${_d}" ]] || return 1
  register_junction_temp "${_d}"
  printf -v "${_out_var}" '%s/%s.py' "${_d}" "${_prefix}"
}

PIN="$("${READER}")"
[[ "${PIN}" =~ ^[0-9a-f]{40}$ ]] || die "reader pin malformed: ${PIN}"

[[ -f "${RECIPE}" ]] || die "missing single-source recipe ${RECIPE}"
RECIPE_BODY="$(cat "${RECIPE}")"
[[ -n "${RECIPE_BODY}" ]] || die "recipe file is empty"
[[ "${RECIPE_BODY}" == *"assay sandbox"* ]] || die "recipe must invoke assay sandbox"
[[ "${RECIPE_BODY}" == *".assay/evidence/nested/"* ]] || die "recipe must write nested discovery path"
[[ "${RECIPE_BODY}" != *"assay run"* ]] || die "recipe must not teach assay run"

if grep -Fq "Run 'assay run'" "${FIXTURE}"; then
  die "fixture action.yml still teaches Run 'assay run' (stale remediation)"
fi
if grep -Fq "assay run --policy" "${FIXTURE}"; then
  die "fixture action.yml still teaches assay run --policy remediation"
fi
grep -Fq 'remediation_recipe.cmd' "${FIXTURE}" || die "fixture action.yml must load remediation_recipe.cmd"
grep -Eq "^commit=${PIN}$" "${PROVENANCE}" || die "PROVENANCE commit does not equal reader pin"

DOC_TEXT="$(cat "${DOC}")"
[[ "${DOC_TEXT}" == *"${RECIPE_BODY}"* ]] || die "docs/guides/github-action.md must embed remediation_recipe.cmd bytes exactly"
if grep -n "Generate with:" -A8 "${DOC}" | grep -Fq "assay ci"; then
  die "docs troubleshooting still generates evidence via assay ci (stale)"
fi
if grep -Fq -- "--out evidence.tar.gz" "${DOC}"; then
  die "docs still export to evidence.tar.gz outside Action discovery roots"
fi

[[ -f "${PRODUCER_SH}" ]] || die "missing owned producer ${PRODUCER_SH}"
[[ -x "${PRODUCER_SH}" ]] || die "owned producer must be executable: ${PRODUCER_SH}"

python3 - "${WORKFLOW}" "${PIN}" "${PRODUCER_SH}" "${EXPECTED_PRODUCER_RUN}" <<'PY'
import json, re, subprocess, sys
from pathlib import Path

wf_path = Path(sys.argv[1])
pin = sys.argv[2]
producer_sh = Path(sys.argv[3])
expected_producer_run = sys.argv[4]
text = wf_path.read_text(encoding="utf-8")

RUBY = r'''
require "json"
require "yaml"
begin
  src = STDIN.read
  walk = lambda do |node|
    if node.is_a?(Psych::Nodes::Mapping)
      keys = node.children.each_slice(2).map { |key, _| key.respond_to?(:value) ? key.value : nil }.compact
      repeated = keys.find { |key| keys.count(key) > 1 }
      if repeated
        STDERR.write("repeated key #{repeated.inspect} in one mapping (the loader would keep the last)")
        exit 2
      end
    end
    (node.children || []).each { |child| walk.call(child) }
  end
  walk.call(YAML.parse(src))
  val = YAML.safe_load(src, aliases: false)
  STDOUT.write(JSON.generate(val))
rescue Psych::SyntaxError, Psych::BadAlias, Psych::DisallowedClass => e
  STDERR.write(e.message)
  exit 2
end
'''

def load_yaml(src: str):
    proc = subprocess.run(
        ["ruby", "-EUTF-8:UTF-8", "-e", RUBY],
        input=src,
        capture_output=True,
        text=True,
        timeout=30,
    )
    if proc.returncode != 0:
        raise SystemExit(f"YAML parse failed: {(proc.stderr or proc.stdout).strip()}")
    return json.loads(proc.stdout)

def step_name(step: dict) -> str:
    name = step.get("name")
    return name.strip() if isinstance(name, str) else ""

def continue_on_error_truthy(step: dict) -> bool:
    """True for boolean true and expression/string forms YAML may yield as str."""
    v = step.get("continue-on-error")
    if v is True:
        return True
    if v is False or v is None:
        return False
    if isinstance(v, (int, float)) and v != 0:
        return True
    if isinstance(v, str):
        s = v.strip().lower()
        if s in ("", "false", "0", "no"):
            return False
        # "true", "yes", "1", or any ${{ ... }} expression — treat as enabling continue
        return True
    return False

def reject_if(label: str, node: dict) -> None:
    if "if" in node:
        raise SystemExit(f"{label} must not set if: (skippable false-green)")

def reject_skippable(label: str, step: dict) -> None:
    reject_if(label, step)
    if continue_on_error_truthy(step):
        raise SystemExit(f"{label} must not set truthy continue-on-error")

def active_shell_lines(src: str) -> list[str]:
    out = []
    for line in src.splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        out.append(s)
    return out

def normalize_run(run: str) -> str:
    # Exact body contract: strip one trailing newline for compare stability.
    return run.replace("\r\n", "\n").rstrip("\n")

# --- owned producer: exact effective body (not mere line presence) ---
EXPECTED_PRODUCER_ACTIVE = [
    "set -euo pipefail",
    'ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"',
    'bash -c "$(cat "${ROOT}/scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd")"',
    "test -f .assay/evidence/nested/sandbox.tar.gz",
]
producer_text = producer_sh.read_text(encoding="utf-8")
active = active_shell_lines(producer_text)
if active != EXPECTED_PRODUCER_ACTIVE:
    raise SystemExit(
        "owned producer effective body mismatch "
        f"(got {active!r}; want {EXPECTED_PRODUCER_ACTIVE!r})"
    )

data = load_yaml(text)

# Ruby YAML maps the workflow key `on:` to boolean true; JSON.generate then
# stringifies that key as "true". This loader always sees data["true"], never "on".
PRODUCER_PATH_ENTRY = "scripts/ci/produce-default-discovery-sandbox-evidence.sh"
on_node = data.get("true")
if not isinstance(on_node, dict):
    raise SystemExit(
        "workflow on: (parsed as key true) must be a mapping "
        f"(got {type(on_node).__name__})"
    )
push = on_node.get("push")
if not isinstance(push, dict):
    raise SystemExit("workflow on.push must be a mapping")
paths = push.get("paths")
if not isinstance(paths, list) or PRODUCER_PATH_ENTRY not in paths:
    raise SystemExit(
        "on.push.paths must include owned producer script entry "
        f"{PRODUCER_PATH_ENTRY!r} (got {paths!r})"
    )
print("ok    workflow-on-push-paths-include-producer")

jobs = data.get("jobs")
if not isinstance(jobs, dict):
    raise SystemExit("workflow has no jobs mapping")

for sibling in ("test-no-bundles", "required-no-bundles-fails", "corrupt-bundle-refused"):
    if sibling not in jobs:
        raise SystemExit(f"missing DoD sibling job {sibling}")

# optional + absent soft path
nb_job = jobs["test-no-bundles"]
reject_if("test-no-bundles job", nb_job)
nb_uses = [
    s for s in (nb_job.get("steps") or [])
    if isinstance(s, dict) and isinstance(s.get("uses"), str) and "assay-action@" in s["uses"]
]
if len(nb_uses) != 1:
    raise SystemExit("test-no-bundles must have exactly one assay-action uses")
if nb_uses[0]["uses"] != f"Rul1an/assay-action@{pin}":
    raise SystemExit("test-no-bundles uses must track reader pin")
with_nb = nb_uses[0].get("with") or {}
if isinstance(with_nb, dict) and with_nb.get("evidence_mode") == "required":
    raise SystemExit("test-no-bundles must remain optional/default (absent soft path)")

OUTCOME_COMPARE = re.compile(
    r"""\[\s*"\$\{(?P<var>[A-Za-z_][A-Za-z0-9_]*)\}"\s*(?:!=|=|==)\s*"failure"\s*\]"""
)

def require_failure_outcome_binding(job_name: str, action: dict, assertion: dict) -> None:
    aid = action.get("id")
    if not isinstance(aid, str) or not aid.strip():
        raise SystemExit(f"{job_name} Action step must set id: for outcome binding")
    env = assertion.get("env")
    if not isinstance(env, dict):
        raise SystemExit(f"{job_name} assertion must set env: outcome binding")
    expected = f"${{{{ steps.{aid}.outcome }}}}"
    bound_vars = [
        k for k, v in env.items()
        if isinstance(k, str) and isinstance(v, str) and v.strip() == expected
    ]
    if not bound_vars:
        raise SystemExit(
            f"{job_name} assertion must bind an env var to exactly {expected} "
            "(word presence of outcome/failure is not enough)"
        )
    run = assertion.get("run")
    if not isinstance(run, str):
        raise SystemExit(f"{job_name} assertion must have run:")
    matched = False
    for var in bound_vars:
        for m in OUTCOME_COMPARE.finditer(run):
            if m.group("var") == var:
                matched = True
                break
        if matched:
            break
    if not matched:
        raise SystemExit(
            f"{job_name} assertion run must compare the bound outcome env var to "
            '"failure" (e.g. [ "${STEP_OUTCOME}" != "failure" ])'
        )

def require_required_fail_job(job_name: str, assert_name: str) -> None:
    job = jobs[job_name]
    reject_if(f"{job_name} job", job)
    if job.get("timeout-minutes") in (None, 0):
        raise SystemExit(f"{job_name} must set timeout-minutes")
    action = assertion = None
    for s in job.get("steps") or []:
        if not isinstance(s, dict):
            continue
        uses = s.get("uses")
        if isinstance(uses, str) and "assay-action@" in uses:
            action = s
        if step_name(s) == assert_name:
            assertion = s
    if action is None:
        raise SystemExit(f"{job_name} missing Action step")
    if action.get("uses") != f"Rul1an/assay-action@{pin}":
        raise SystemExit(f"{job_name} uses must track reader pin")
    with_val = action.get("with") or {}
    if not isinstance(with_val, dict) or with_val.get("evidence_mode") != "required":
        raise SystemExit(f"{job_name} must set evidence_mode: required")
    if "bundles" in with_val and job_name == "required-no-bundles-fails":
        raise SystemExit(f"{job_name} must omit bundles:")
    if assertion is None or not isinstance(assertion.get("run"), str):
        raise SystemExit(f"{job_name} missing assertion run")
    reject_if(f"{job_name} action", action)
    if not continue_on_error_truthy(action):
        raise SystemExit(
            f"{job_name} Action step must set truthy continue-on-error "
            "(boolean true or string/expression) so the assertion runs"
        )
    reject_skippable(f"{job_name} assertion", assertion)
    # Exact effective assertion body (early exit 0 is not equivalent to regex presence).
    if job_name == "required-no-bundles-fails":
        expected_run = """set -euo pipefail
if [ "${STEP_OUTCOME}" != "failure" ]; then
  echo "ERROR: expected required mode with zero bundles to fail"
  exit 1
fi
if [ "${EVIDENCE_STATE}" = "verified" ]; then
  echo "ERROR: zero bundles must not report verified"
  exit 1
fi
"""
        expected_env = {
            "STEP_OUTCOME": "${{ steps.review.outcome }}",
            "EVIDENCE_STATE": "${{ steps.review.outputs.evidence_state }}",
        }
    else:
        raise SystemExit(f"no exact assertion contract for {job_name}")
    if normalize_run(assertion["run"]) != normalize_run(expected_run):
        raise SystemExit(
            f"{job_name} assertion run must match exact effective body "
            "(dead/early-exit assertion is not OK)"
        )
    aenv = assertion.get("env") if isinstance(assertion.get("env"), dict) else {}
    if aenv != expected_env:
        raise SystemExit(f"{job_name} assertion env must match exactly (got {aenv!r})")
    require_failure_outcome_binding(job_name, action, assertion)

require_required_fail_job(
    "required-no-bundles-fails",
    "Assert required mode fails without bundles",
)

# corrupt job
cj = jobs["corrupt-bundle-refused"]
reject_if("corrupt-bundle-refused job", cj)
if cj.get("timeout-minutes") in (None, 0):
    raise SystemExit("corrupt-bundle-refused must set timeout-minutes")
plant = action = assertion = None
for s in cj.get("steps") or []:
    if not isinstance(s, dict):
        continue
    n = step_name(s)
    if n == "Plant corrupted evidence bundle":
        plant = s
    uses = s.get("uses")
    if isinstance(uses, str) and "assay-action@" in uses:
        action = s
    if n == "Assert corrupted bundle is refused":
        assertion = s
if plant is None or not isinstance(plant.get("run"), str):
    raise SystemExit("corrupt-bundle-refused missing plant step")
pr = plant["run"]
if not any(x in pr for x in ("dd ", "truncate", "corrupt")):
    raise SystemExit("corrupt plant step must actually corrupt bytes")
if action is None or action.get("uses") != f"Rul1an/assay-action@{pin}":
    raise SystemExit("corrupt-bundle-refused uses must track reader pin")
with_c = action.get("with") or {}
if not isinstance(with_c, dict) or with_c.get("evidence_mode") != "required":
    raise SystemExit("corrupt-bundle-refused must set evidence_mode: required")
if assertion is None or not isinstance(assertion.get("run"), str):
    raise SystemExit("corrupt-bundle-refused missing assertion")
reject_skippable("corrupt plant", plant)
reject_if("corrupt action", action)
if not continue_on_error_truthy(action):
    raise SystemExit("corrupt Action step must set truthy continue-on-error")
reject_skippable("corrupt assertion", assertion)
EXPECTED_CORRUPT_ASSERT_RUN = """set -euo pipefail
if [ "${STEP_OUTCOME}" != "failure" ]; then
  echo "ERROR: expected corrupted bundle review to fail"
  exit 1
fi
if [ "${VERIFIED}" = "true" ] || [ "${EVIDENCE_STATE}" = "verified" ]; then
  echo "ERROR: corrupted bundle must not be verified"
  exit 1
fi
"""
EXPECTED_CORRUPT_ASSERT_ENV = {
    "STEP_OUTCOME": "${{ steps.review.outcome }}",
    "EVIDENCE_STATE": "${{ steps.review.outputs.evidence_state }}",
    "VERIFIED": "${{ steps.review.outputs.verified }}",
}
if normalize_run(assertion["run"]) != normalize_run(EXPECTED_CORRUPT_ASSERT_RUN):
    raise SystemExit(
        "corrupt-bundle-refused assertion run must match exact effective body "
        "(dead/early-exit assertion is not OK)"
    )
caenv = assertion.get("env") if isinstance(assertion.get("env"), dict) else {}
if caenv != EXPECTED_CORRUPT_ASSERT_ENV:
    raise SystemExit(f"corrupt assertion env must match exactly (got {caenv!r})")
require_failure_outcome_binding("corrupt-bundle-refused", action, assertion)

job = jobs.get("default-discovery-sandbox-junction")
if not isinstance(job, dict):
    raise SystemExit("missing default-discovery-sandbox-junction job")
reject_if("junction job", job)
if continue_on_error_truthy(job):
    raise SystemExit("junction job must not set truthy continue-on-error")
if job.get("timeout-minutes") in (None, 0):
    raise SystemExit("junction job must set timeout-minutes")

COUNTS_STEP_NAME = "Assert the published counts equal the CLI report"
producer = review = assertion = None
counts_steps = []
junction_steps = [s for s in (job.get("steps") or []) if isinstance(s, dict)]
for step in junction_steps:
    n = step_name(step)
    if n == "Produce evidence with published remediation recipe":
        producer = step
    elif n == "Review with required default discovery":
        review = step
    elif n == "Assert verified discovery and nonempty index digest":
        assertion = step
    elif n == COUNTS_STEP_NAME:
        counts_steps.append(step)

if producer is None or review is None or assertion is None:
    raise SystemExit("junction missing producer/review/assertion step")
if len(counts_steps) != 1:
    raise SystemExit(
        f"junction must have exactly one step named {COUNTS_STEP_NAME!r} (got {len(counts_steps)})"
    )
counts = counts_steps[0]

for label, step in (
    ("producer", producer), ("review", review), ("assertion", assertion), ("counts", counts),
):
    reject_skippable(f"junction {label}", step)

run = producer.get("run")
if not isinstance(run, str):
    raise SystemExit("producer must have run:")
if normalize_run(run) != expected_producer_run:
    raise SystemExit(
        "producer run body must be exactly the owned-script invoke "
        f"{expected_producer_run!r} (got {normalize_run(run)!r})"
    )

if review.get("uses") != f"Rul1an/assay-action@{pin}":
    raise SystemExit(f"review uses must be Rul1an/assay-action@{pin}")
with_val = review.get("with")
if not isinstance(with_val, dict):
    raise SystemExit("review with: must be a mapping")
if with_val.get("evidence_mode") != "required":
    raise SystemExit("review must set evidence_mode: required")
if "bundles" in with_val:
    raise SystemExit("review must omit bundles: (default discovery only)")

arun = assertion.get("run")
env = assertion.get("env") if isinstance(assertion.get("env"), dict) else {}
joined = arun if isinstance(arun, str) else ""
joined += "\n" + "\n".join(f"{k}={v}" for k, v in env.items())
if not isinstance(arun, str):
    raise SystemExit("assertion must have a run script")
if "verified" not in joined.lower():
    raise SystemExit("assertion must check verified")
if "INDEX_DIGEST" not in joined and "evidence_index_digest" not in joined:
    raise SystemExit("assertion must check evidence_index_digest")
if "nested/sandbox.tar.gz" not in arun:
    raise SystemExit("assertion must pin nested sandbox path")

EXPECTED_ASSERTION_RUN = """set -euo pipefail
test "${EVIDENCE_STATE}" = "verified"
test "${VERIFIED}" = "true"
test -n "${INDEX_DIGEST}"
test -f "${INDEX_PATH}"
python3 -c '
import hashlib, json, sys
path, digest = sys.argv[1], sys.argv[2]
raw = open(path, "rb").read()
assert hashlib.sha256(raw).hexdigest() == digest
data = json.loads(raw)
assert data.get("complete") is True
assert len(data.get("bundles") or []) >= 1
row = data["bundles"][0]
assert row["path"] == ".assay/evidence/nested/sandbox.tar.gz"
assert row["source"] == "discovered"
assert row["integrity"] == "verified"
' "${INDEX_PATH}" "${INDEX_DIGEST}"
"""
if normalize_run(arun) != normalize_run(EXPECTED_ASSERTION_RUN):
    raise SystemExit(
        "junction assertion run body must match exact effective contract "
        "(early exit / reordered checks are not equivalent)"
    )
EXPECTED_ASSERTION_ENV = {
    "EVIDENCE_STATE": "${{ steps.review.outputs.evidence_state }}",
    "VERIFIED": "${{ steps.review.outputs.verified }}",
    "INDEX_DIGEST": "${{ steps.review.outputs.evidence_index_digest }}",
    "INDEX_PATH": "${{ steps.review.outputs.evidence_index_path }}",
}
if env != EXPECTED_ASSERTION_ENV:
    raise SystemExit(f"junction assertion env must match exactly (got {env!r})")

# --- counts: the Action's published counts equal the CLI's own report for the same bundle ---
# The oracle is the CLI on PATH, on the bundle the Action reviewed. The bundle must carry a finding:
# equal zeros also hold for an Action that counts nothing, which is what the pin before v3.3.0 did.
EXPECTED_COUNTS_RUN = """set -euo pipefail
command -v jq >/dev/null || { echo "::error::jq is not on PATH; the counts cannot be compared"; exit 1; }
report="$(assay evidence lint --format json --fail-on none .assay/evidence/nested/sandbox.tar.gz)"
jq -e '.summary' <<<"${report}" >/dev/null || { echo "::error::The CLI report carries no summary; the counts cannot be compared"; exit 1; }
cli_errors="$(jq -er '.summary.errors' <<<"${report}")"
cli_warnings="$(jq -er '.summary.warnings' <<<"${report}")"
echo "CLI: errors=${cli_errors} warnings=${cli_warnings}"
echo "Action: errors=${FINDINGS_ERROR} warnings=${FINDINGS_WARN}"
test "$((cli_errors + cli_warnings))" -ge 1
test "${FINDINGS_ERROR}" = "${cli_errors}"
test "${FINDINGS_WARN}" = "${cli_warnings}"
"""
EXPECTED_COUNTS_ENV = {
    "FINDINGS_ERROR": "${{ steps.review.outputs.findings_error }}",
    "FINDINGS_WARN": "${{ steps.review.outputs.findings_warn }}",
}
if set(counts) != {"name", "shell", "env", "run"}:
    raise SystemExit(f"junction counts step keys must be name/shell/env/run (got {sorted(counts)!r})")
if counts.get("shell") != "bash":
    raise SystemExit("junction counts step must use shell: bash")
if not isinstance(counts.get("run"), str) or normalize_run(counts["run"]) != normalize_run(EXPECTED_COUNTS_RUN):
    raise SystemExit(
        "junction counts run body must match exact effective contract "
        "(early exit / dropped comparison / dropped finding control are not equivalent)"
    )
if counts.get("env") != EXPECTED_COUNTS_ENV:
    raise SystemExit(f"junction counts env must match exactly (got {counts.get('env')!r})")
if review.get("id") != "review":
    raise SystemExit("junction review step must keep id: review (the counts step reads its outputs)")
if sum(1 for s in junction_steps if s.get("id") == "review") != 1:
    raise SystemExit("junction must have exactly one step with id: review (the counts step reads that id)")
# Nothing outside the counts step may set its environment, shell or directory.
for key in ("env", "defaults"):
    if key in job:
        raise SystemExit(f"junction job must not set {key}: (the counts step sets its own env and shell)")
if "defaults" in data:
    raise SystemExit("workflow must not set defaults: (the counts step sets its own shell)")
if not (junction_steps.index(review) < junction_steps.index(counts)):
    raise SystemExit("junction counts step must run after the review step")
later_action = [
    s for s in junction_steps[junction_steps.index(review) + 1:]
    if isinstance(s.get("uses"), str) and "assay-action@" in s["uses"]
]
if later_action:
    raise SystemExit("junction must not run the Action again after the reviewed step")
if with_val.get("fail_on") != "error":
    raise SystemExit("junction review must gate on fail_on: error")

# --- rules not run: the Action's pack_rules_not_run equals the CLI's own list, same pack, same bundle ---
# The pack carries one rule the engine cannot run. Without such a rule both sides are 0, which also
# holds for an Action that never reads the list, and that is every pin before v3.4.0.
# The review gates at error: the rule that was not run has severity error and no finding, so the
# CLI gate passes, and an Action that fails on its own count of rules not run stops the job.
# Not shown by this job: a pack gate that trips.
NOT_RUN_JOB = "pack-rules-not-run"
nr_job = jobs.get(NOT_RUN_JOB)
if not isinstance(nr_job, dict):
    raise SystemExit(f"missing {NOT_RUN_JOB} job")
NOT_RUN_JOB_KEYS = {"name", "runs-on", "timeout-minutes", "needs", "permissions", "steps"}
if set(nr_job) != NOT_RUN_JOB_KEYS:
    raise SystemExit(
        f"{NOT_RUN_JOB} job keys must be exactly {sorted(NOT_RUN_JOB_KEYS)!r} "
        f"(got {sorted(nr_job)!r}; if, continue-on-error, env and defaults are refused)"
    )
if nr_job.get("timeout-minutes") in (None, 0):
    raise SystemExit(f"{NOT_RUN_JOB} job must set timeout-minutes")
if nr_job.get("runs-on") != "ubuntu-24.04":
    raise SystemExit(f"{NOT_RUN_JOB} job must run on ubuntu-24.04 (got {nr_job.get('runs-on')!r})")
NOT_RUN_PERMISSIONS = {"contents": "read", "security-events": "write"}
if nr_job.get("permissions") != NOT_RUN_PERMISSIONS:
    raise SystemExit(
        f"{NOT_RUN_JOB} job permissions must be exactly {NOT_RUN_PERMISSIONS!r} (got {nr_job.get('permissions')!r})"
    )
if nr_job.get("needs") != "build-assay-cli":
    raise SystemExit(f"{NOT_RUN_JOB} job must need build-assay-cli (the CLI under test is the oracle)")

EXPECTED_NOT_RUN_TAIL = [
    {
        "name": "Setup evidence directory with fixture",
        "shell": "bash",
        "run": """set -euo pipefail
mkdir -p .assay/evidence
cp tests/fixtures/evidence/test-bundle.tar.gz .assay/evidence/
""",
    },
    {
        "name": "Create a pack with one rule the engine cannot run",
        "shell": "bash",
        "run": """set -euo pipefail
cat > rules-not-run-pack.yaml <<'EOF'
name: action-rules-not-run
version: "1.0.0"
kind: quality
description: One rule this engine cannot run and one it can
author: test
license: Apache-2.0
requires:
  assay_min_version: ">=3.3.0"
rules:
  - id: ARN-001
    severity: error
    description: a check type this engine does not know
    check:
      type: not_a_check_type
      min: 1
  - id: ARN-002
    severity: warning
    description: needs an event that never occurs
    event_types: [assay.never.emitted]
    check:
      type: event_count
      min: 1
EOF
""",
    },
    {
        "name": "Review with the pack",
        "id": "pack_review",
        "uses": f"Rul1an/assay-action@{pin}",
        "with": {
            "bundles": ".assay/evidence/*.tar.gz",
            "fail_on": "error",
            "pack": "./rules-not-run-pack.yaml",
        },
    },
    {
        "name": "Assert the published rules-not-run count equals the CLI report",
        "shell": "bash",
        "env": {
            "PACK_STATUS": "${{ steps.pack_review.outputs.pack_status }}",
            "PACK_RULES_NOT_RUN": "${{ steps.pack_review.outputs.pack_rules_not_run }}",
        },
        "run": """set -euo pipefail
command -v jq >/dev/null || { echo "::error::jq is not on PATH; the count cannot be compared"; exit 1; }
report="$(assay evidence lint --format json --fail-on none --pack ./rules-not-run-pack.yaml .assay/evidence/test-bundle.tar.gz)"
jq -e '.skipped_rules | type == "array"' <<<"${report}" >/dev/null || { echo "::error::The CLI report carries no list of rules it did not run; the count cannot be compared"; exit 1; }
cli_not_run="$(jq -er '.skipped_rules | map(.rule_id) | unique | length' <<<"${report}")"
echo "CLI: rules not run=${cli_not_run}"
echo "Action: pack_status=${PACK_STATUS} pack_rules_not_run=${PACK_RULES_NOT_RUN}"
test "${PACK_STATUS}" = "success"
assay evidence lint --fail-on error --pack ./rules-not-run-pack.yaml .assay/evidence/test-bundle.tar.gz >/dev/null || { echo "::error::The CLI gate at error fails on this pack although the Action step passed"; exit 1; }
test "${cli_not_run}" -ge 1
test "${PACK_RULES_NOT_RUN}" = "${cli_not_run}"
""",
    },
]

def normalized_step(step):
    out = dict(step)
    if isinstance(out.get("run"), str):
        out["run"] = normalize_run(out["run"])
    return out

nr_steps = nr_job.get("steps")
if not isinstance(nr_steps, list) or not all(isinstance(s, dict) for s in nr_steps):
    raise SystemExit(f"{NOT_RUN_JOB} steps must be a list of mappings")
if len(nr_steps) <= len(EXPECTED_NOT_RUN_TAIL):
    raise SystemExit(f"{NOT_RUN_JOB} must install the CLI before its last {len(EXPECTED_NOT_RUN_TAIL)} steps")
# The last four steps are pinned whole: any key, value or line that differs is refused, so a step
# after the assertion, a skipped step and an edited script all land here.
nr_tail = nr_steps[-len(EXPECTED_NOT_RUN_TAIL):]
for got, want in zip(nr_tail, EXPECTED_NOT_RUN_TAIL):
    if normalized_step(got) != normalized_step(want):
        raise SystemExit(
            f"{NOT_RUN_JOB} step {want['name']!r} must match the exact contract "
            f"(got {normalized_step(got)!r})"
        )
# The steps before the pinned four install the CLI. They may not run the Action or carry an id.
for step in nr_steps[:-len(EXPECTED_NOT_RUN_TAIL)]:
    if isinstance(step.get("uses"), str) and "assay-action@" in step["uses"]:
        raise SystemExit(f"{NOT_RUN_JOB} must run the Action once, in the pinned review step")
    if "id" in step:
        raise SystemExit(f"{NOT_RUN_JOB} install steps must not carry an id (the assertion reads pack_review)")
# The steps before them install the CLI. They are not pinned by text, so an action bump needs no
# edit here, but they must be the same steps the junction job installs with: a change to the
# install in this job alone (a skipped step, another PATH entry) is refused.
junction_install = junction_steps[:junction_steps.index(producer)]
if nr_steps[:-len(EXPECTED_NOT_RUN_TAIL)] != junction_install:
    raise SystemExit(
        f"{NOT_RUN_JOB} install steps must equal the install steps of default-discovery-sandbox-junction"
    )

# A valid pack must fail through its finding, not a load error or a base-bundle gate.
GATE_JOB = "pack-gate-failure"
gate_job = jobs.get(GATE_JOB)
if not isinstance(gate_job, dict):
    raise SystemExit("missing pack-gate-failure job")
gate_assertion = """set -euo pipefail
command -v jq >/dev/null
# No pack: the same threshold passes. This isolates the pack's finding.
assay evidence lint --fail-on warning .assay/evidence/test-bundle.tar.gz
report="$(assay evidence lint --format json --fail-on none --pack ./gate-pack.yaml .assay/evidence/test-bundle.tar.gz)"
jq -e '.findings | any(.rule_id == "action-gate-test@1.0.0:AGT-001" and .severity == "Warn")' <<<"${report}"
code=0
assay evidence lint --fail-on warning --pack ./gate-pack.yaml .assay/evidence/test-bundle.tar.gz || code=$?
test "${code}" -eq 1
test "${ACTION_OUTCOME}" = "failure"
test "${PACK_STATUS}" = "success"
test -z "${PACK_ERROR_KIND}"
echo "Pack finding trips both CLI and Action gates; pack loaded successfully"
"""
gate_tail = [
    {"name": "Prepare pack gate fixture", "shell": "bash", "run": """set -euo pipefail
mkdir -p .assay/evidence
cp tests/fixtures/evidence/test-bundle.tar.gz .assay/evidence/
cp scripts/ci/fixtures/assay-action-pin/gate-pack.yaml gate-pack.yaml
"""},
    {"name": "Review with a failing pack gate", "id": "gate_review",
     "continue-on-error": True, "uses": f"Rul1an/assay-action@{pin}",
     "with": {"bundles": ".assay/evidence/*.tar.gz", "fail_on": "warning",
              "pack": "./gate-pack.yaml", "sarif": "false", "comment_diff": "false"}},
    {"name": "Assert pack finding fails both gates", "shell": "bash",
     "env": {"ACTION_OUTCOME": "${{ steps.gate_review.outcome }}",
             "PACK_STATUS": "${{ steps.gate_review.outputs.pack_status }}",
             "PACK_ERROR_KIND": "${{ steps.gate_review.outputs.pack_error_kind }}"},
     "run": gate_assertion},
]
expected_gate_job = {
    "name": "Pack finding trips the gate", "runs-on": "ubuntu-24.04",
    "timeout-minutes": 20, "needs": "build-assay-cli", "permissions": {"contents": "read"},
    "steps": junction_install + gate_tail,
}
# Closed job shape also refuses skips, ignored assertions and inert shells.
got_gate = dict(gate_job)
got_gate["steps"] = [normalized_step(step) for step in gate_job.get("steps", [])]
expected_gate_job["steps"] = [normalized_step(step) for step in expected_gate_job["steps"]]
if got_gate != expected_gate_job:
    raise SystemExit("pack-gate-failure job must match the exact contract")
print("ok    pack-gate-failure-exact-job")

print("ok    pack-rules-not-run-exact-job")
print("ok    junction-counts-exact-body")
print("ok    junction-job-parsed-contract")
print("ok    sibling-dod-cells")
print("ok    owned-producer-effective-body")
print("ok    junction-assertion-exact-body")
PY

ok "pin-recipe-doc-workflow-junction"

# Behavioral producer: early exit 0 leaves lookalike lines but never runs assay.
run_producer_behavior() {
  local prod="$1"
  local sand out rc
  sand="$(mktemp -d "${TMPDIR:-/tmp}/2778-prod-behav.XXXXXX")"
  mkdir -p "${sand}/bin" "${sand}/work"
  cat >"${sand}/bin/assay" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
marker_dir="${ASSAY_JUNCTION_BEHAVIOR_DIR:?}"
: >"${marker_dir}/assay-called"
bundle=""
prev=""
for a in "$@"; do
  if [[ "${prev}" == "--bundle" ]]; then
    bundle="${a}"
  fi
  prev="${a}"
done
[[ -n "${bundle}" ]] || exit 1
mkdir -p "$(dirname "${bundle}")"
printf 'mock-bundle\n' >"${bundle}"
exit 0
MOCK
  chmod +x "${sand}/bin/assay"
  out="${sand}/out.txt"
  rc=0
  (
    cd "${sand}/work"
    export ASSAY_JUNCTION_BEHAVIOR_DIR="${sand}"
    PATH="${sand}/bin:/usr/bin:/bin" bash "${prod}"
  ) >"${out}" 2>&1 || rc=$?
  if [[ "${rc}" -ne 0 ]]; then
    echo "action-discovery-junction: producer behavioral run rc=${rc}" >&2
    cat "${out}" >&2 || true
    rm -rf "${sand}"
    return 1
  fi
  if [[ ! -f "${sand}/assay-called" ]]; then
    echo "action-discovery-junction: producer never invoked assay (non-executed body)" >&2
    rm -rf "${sand}"
    return 1
  fi
  if [[ ! -f "${sand}/work/.assay/evidence/nested/sandbox.tar.gz" ]]; then
    echo "action-discovery-junction: producer did not create nested sandbox bundle" >&2
    rm -rf "${sand}"
    return 1
  fi
  rm -rf "${sand}"
  return 0
}

if ! run_producer_behavior "${PRODUCER_SH}"; then
  die "owned producer failed behavioral execution check"
fi
ok "owned-producer-behavioral"

# Fixture Action discovery execution + pin filter + bounded doc/path contracts.
# Executes the uniquely selected discover run body from the pinned fixture
# action.yml (YAML-parsed). Host-orphan find/compgen demos are not a substitute.
# This covers discovery candidate paths only — not the real indexer or earlier Action steps.
check_explicit_glob_and_pin_filter() {
  local action_yml="${ASSAY_JUNCTION_ACTION_YML:-${ROOT}/scripts/ci/fixtures/assay-action-pin/action.yml}"
  local doc_path="${ASSAY_JUNCTION_DOC:-${DOC}}"

  grep -Fq 'if [ -z "$BUNDLES_PATTERN" ]; then' "${action_yml}" \
    || die "pinned action.yml missing empty-bundles find branch"
  grep -Fq 'compgen -G "$BUNDLES_PATTERN"' "${action_yml}" \
    || die "pinned action.yml missing compgen -G explicit branch"
  grep -Fq './.assay/evidence/*.tar.gz' "${action_yml}" \
    || die "pinned action.yml missing find default discovery"

  # Bounded doc contract (not a full prose snapshot).
  grep -Fq 'does **not**' "${doc_path}" \
    || die "docs must state explicit bundles does not (enable globstar)"
  grep -Fq 'enable `globstar`' "${doc_path}" \
    || die "docs must name globstar for explicit bundles"
  grep -Fq 'omit `bundles` instead' "${doc_path}" \
    || die "docs must tell readers to omit bundles for recursive default"
  grep -Fq "attests which program the sandbox started, not its effects and not that a test suite" "${doc_path}" \
    || die "docs dry-run recipe must say started-program-only (not effects, not suite pass)"

  local glob_scratch capture_default capture_star mock_action run_body pg_runner child_presence
  glob_scratch="$(mktemp -d "${TMPDIR:-/tmp}/2802-glob-depth.XXXXXX")"
  register_junction_temp "${glob_scratch}"
  mkdir -p "${glob_scratch}/.assay/evidence/mid/deep"
  : >"${glob_scratch}/.assay/evidence/top.tar.gz"
  : >"${glob_scratch}/.assay/evidence/mid/nested.tar.gz"
  : >"${glob_scratch}/.assay/evidence/mid/deep/deeper.tar.gz"

  mock_action="$(mktemp -d "${TMPDIR:-/tmp}/2802-mock-action.XXXXXX")"
  register_junction_temp "${mock_action}"
  mkdir -p "${mock_action}/scripts"
  capture_default="${glob_scratch}/captured-default.txt"
  capture_star="${glob_scratch}/captured-star.txt"

  # Shared runner: new session/process group; on wall timeout TERM then KILL the group.
  # Descendant cleanup is only claimed where the synthetic child probe below measures it.
  allocate_python_scratch pg_runner "2802-pg-runner"
  cat >"${pg_runner}" <<'PYPG'
import json
import os
import signal
import subprocess
import sys
import time

# Retained host evidence (2026-09-05, macOS, this worktree):
#   After cooperative TERM wiped the group, bare
#     os.killpg(pgid, signal.SIGKILL)
#   raised PermissionError errno=1 strerror='Operation not permitted'
#   (child already dead; parent.poll=-15). Same for os.killpg(pgid, 0).
#   With a live TERM-ignoring child, killpg(0)/KILL returned ok and reaped it.
# Policy: retained spawn pgid; TERM; full bounded grace (no membership poll);
# always KILL same pgid. ESRCH=absence. EPERM=UNAVAILABLE (rc 125; do not claim
# cleanup). No ps / no per-pid fallback.


class CleanupUnavailable(Exception):
    """killpg returned EPERM; cleanup not proven."""


def _killpg(pgid: int, sig: int) -> str:
    """Return 'ok' or 'ESRCH'. Raise CleanupUnavailable on EPERM."""
    try:
        os.killpg(pgid, sig)
        return "ok"
    except ProcessLookupError:
        return "ESRCH"
    except PermissionError as exc:
        raise CleanupUnavailable(
            f"os.killpg({pgid}, {int(sig)}) EPERM errno={exc.errno} "
            f"strerror={exc.strerror!r}"
        ) from exc


def terminate_process_group(
    proc,
    pgid: int,
    *,
    term_grace_s: float = 2.0,
    kill_grace_s: float = 2.0,
) -> None:
    """Retained spawn pgid: TERM, bounded grace, KILL same group; reap proc.

    Direct-child exit is not group absence. No ps. EPERM is never ignored.
    """
    _killpg(pgid, signal.SIGTERM)
    # Full grace — do not poll killpg(0) (can EPERM while members still dying).
    time.sleep(term_grace_s)
    # Always escalate KILL on the retained pgid (leader exit must not skip this).
    _killpg(pgid, signal.SIGKILL)

    if proc.poll() is None:
        try:
            proc.wait(timeout=kill_grace_s)
        except subprocess.TimeoutExpired:
            try:
                proc.kill()
            except (ProcessLookupError, PermissionError):
                pass
            try:
                proc.wait(timeout=kill_grace_s)
            except subprocess.TimeoutExpired:
                pass
    else:
        try:
            proc.wait(timeout=0)
        except subprocess.TimeoutExpired:
            pass


def main() -> int:
    if len(sys.argv) < 4:
        print("usage: pg_runner.py TIMEOUT_S CWD ENV_JSON CMD...", file=sys.stderr)
        return 2
    timeout_s = float(sys.argv[1])
    cwd = sys.argv[2]
    env_overlay = json.loads(sys.argv[3])
    cmd = sys.argv[4:]
    env = os.environ.copy()
    env.update({str(k): str(v) for k, v in env_overlay.items()})
    term_grace_s = float(env.get("ASSAY_PG_TERM_GRACE_S", "2.0"))
    kill_grace_s = float(env.get("ASSAY_PG_KILL_GRACE_S", "2.0"))
    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        start_new_session=True,
    )
    try:
        pgid = os.getpgid(proc.pid)
    except ProcessLookupError:
        pgid = proc.pid
    try:
        proc.wait(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        try:
            terminate_process_group(
                proc,
                pgid,
                term_grace_s=term_grace_s,
                kill_grace_s=kill_grace_s,
            )
        except CleanupUnavailable as exc:
            print(
                f"fixture discover wall timeout after {timeout_s}s: "
                f"process-group cleanup UNAVAILABLE for pgid={pgid}: {exc}",
                file=sys.stderr,
            )
            return 125
        print(
            f"fixture discover wall timeout after {timeout_s}s "
            f"(process group TERM/KILL completed for pgid={pgid})",
            file=sys.stderr,
        )
        return 124
    return int(proc.returncode or 0)


if __name__ == "__main__":
    raise SystemExit(main())
PYPG

  # Shared probe predicate: os.kill(pid, 0) errno-aware. Only ESRCH == absent.
  allocate_python_scratch child_presence "2802-child-presence"
  cat >"${child_presence}" <<'PYPRES'
import errno
import os
import sys


def classify_pid(pid: int) -> str:
    """Return alive | absent | unavailable. Only ESRCH is absence."""
    try:
        os.kill(pid, 0)
        return "alive"
    except ProcessLookupError:
        return "absent"
    except PermissionError:
        return "unavailable"
    except OSError as exc:
        if exc.errno == errno.ESRCH:
            return "absent"
        return "unavailable"


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: child_presence.py PID", file=sys.stderr)
        return 2
    try:
        pid = int(sys.argv[1])
    except ValueError:
        print("unavailable", flush=True)
        return 2
    status = classify_pid(pid)
    print(status, flush=True)
    if status == "absent":
        return 0
    if status == "alive":
        return 1
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
PYPRES

  cat >"${mock_action}/scripts/build_evidence_index.sh" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
# Minimal stand-in: record the discover step's raw candidate paths. Not the real indexer.
: "${BUNDLES_FILE:?}"
: "${GITHUB_OUTPUT:?}"
: "${ASSAY_DISCOVERY_CAPTURE:?}"
cp "${BUNDLES_FILE}" "${ASSAY_DISCOVERY_CAPTURE}"
n=0
if [[ -s "${BUNDLES_FILE}" ]]; then
  n="$(grep -c . "${BUNDLES_FILE}" || true)"
fi
{
  echo "count=${n}"
  if [[ "${n}" -gt 0 ]]; then
    echo "found=true"
  else
    echo "found=false"
  fi
} >>"${GITHUB_OUTPUT}"
MOCK
  chmod +x "${mock_action}/scripts/build_evidence_index.sh"

  run_body="$(
    python3 - "${action_yml}" <<'PYDISC'
import json
import subprocess
import sys
from pathlib import Path

RUBY = r"""
require "json"
require "yaml"
begin
  src = STDIN.read
  walk = lambda do |node|
    if node.is_a?(Psych::Nodes::Mapping)
      keys = node.children.each_slice(2).map { |key, _| key.respond_to?(:value) ? key.value : nil }.compact
      repeated = keys.find { |key| keys.count(key) > 1 }
      if repeated
        STDERR.write("repeated key #{repeated.inspect} in one mapping (the loader would keep the last)")
        exit 2
      end
    end
    (node.children || []).each { |child| walk.call(child) }
  end
  walk.call(YAML.parse(src))
  val = YAML.safe_load(src, aliases: false)
  STDOUT.write(JSON.generate(val))
rescue Psych::SyntaxError, Psych::BadAlias, Psych::DisallowedClass => e
  STDERR.write(e.message)
  exit 2
end
"""

path = Path(sys.argv[1])
raw = path.read_text(encoding="utf-8")
proc = subprocess.run(
    ["ruby", "-EUTF-8:UTF-8", "-e", RUBY],
    input=raw,
    capture_output=True,
    text=True,
    timeout=30,
)
if proc.returncode != 0:
    raise SystemExit(
        "action.yml YAML parse failed: " + (proc.stderr or proc.stdout).strip()
    )
data = json.loads(proc.stdout)
runs = data.get("runs") if isinstance(data, dict) else None
steps = (runs or {}).get("steps") if isinstance(runs, dict) else None
if not isinstance(steps, list):
    raise SystemExit("action.yml runs.steps missing")
discover = [s for s in steps if isinstance(s, dict) and s.get("id") == "discover"]
if len(discover) == 0:
    raise SystemExit("discover step absent")
if len(discover) > 1:
    raise SystemExit("discover step duplicated")
step = discover[0]
if step.get("shell") != "bash":
    raise SystemExit("discover step shell must be bash")
body = step.get("run")
if not isinstance(body, str) or not body.strip():
    raise SystemExit("discover run body missing")
sys.stdout.write(body)
PYDISC
  )" || die "failed to extract unique fixture discover run body"

  run_fixture_discover() {
    local pattern="$1"
    local capture="$2"
    local ghub_out run_tmp env_json rc
    ghub_out="$(mktemp "${TMPDIR:-/tmp}/2802-ghout.XXXXXX")"
    run_tmp="$(mktemp "${TMPDIR:-/tmp}/2802-discover-run.XXXXXX")"
    register_junction_temp "${ghub_out}"
    register_junction_temp "${run_tmp}"
    printf '%s\n' "${run_body}" >"${run_tmp}"
    mkdir -p "${glob_scratch}/runner-temp"
    # Known fixture env only; no GitHub expression expansion.
    # Wall-clock bound via process-group TERM/KILL (not bare subprocess.run timeout).
    env_json="$(python3 -c 'import json,sys; print(json.dumps({
      "BUNDLES_PATTERN": sys.argv[1],
      "EVIDENCE_MODE": "optional",
      "SANDBOX_BUNDLE": "",
      "RUNNER_TEMP": sys.argv[2],
      "GITHUB_WORKSPACE": sys.argv[3],
      "GITHUB_ACTION_PATH": sys.argv[4],
      "GITHUB_OUTPUT": sys.argv[5],
      "ASSAY_DISCOVERY_CAPTURE": sys.argv[6],
    }))' "${pattern}" "${glob_scratch}/runner-temp" "${glob_scratch}" "${mock_action}" "${ghub_out}" "${capture}")"
    set +e
    python3 "${pg_runner}" 30 "${glob_scratch}" "${env_json}" bash "${run_tmp}"
    rc=$?
    set -e
    rm -f "${run_tmp}" "${ghub_out}"
    [[ "${rc}" -eq 0 ]] || return 1
    return 0
  }

  run_fixture_discover "" "${capture_default}" \
    || die "fixture discover (default) exited non-zero"
  [[ -f "${capture_default}" ]] || die "default discover left no captured candidate list"
  mapfile -t FIND_HITS < <(sort "${capture_default}")
  [[ "${#FIND_HITS[@]}" -eq 3 ]] \
    || die "default fixture discover must hit top+mid+deep (got ${#FIND_HITS[@]}: ${FIND_HITS[*]})"
  [[ "${FIND_HITS[0]}" == "./.assay/evidence/mid/deep/deeper.tar.gz" ]] \
    || die "default missing deeper path (got ${FIND_HITS[*]})"
  [[ "${FIND_HITS[1]}" == "./.assay/evidence/mid/nested.tar.gz" ]] \
    || die "default missing mid path (got ${FIND_HITS[*]})"
  [[ "${FIND_HITS[2]}" == "./.assay/evidence/top.tar.gz" ]] \
    || die "default missing top path (got ${FIND_HITS[*]})"

  run_fixture_discover ".assay/evidence/**/*.tar.gz" "${capture_star}" \
    || die "fixture discover (explicit **) exited non-zero"
  [[ -f "${capture_star}" ]] || die "explicit discover left no captured candidate list"
  mapfile -t STAR_HITS < <(sort "${capture_star}")
  [[ "${#STAR_HITS[@]}" -eq 1 ]] \
    || die "explicit ** without globstar must hit exactly one mid-level path (got ${#STAR_HITS[@]}: ${STAR_HITS[*]})"
  [[ "${STAR_HITS[0]}" == ".assay/evidence/mid/nested.tar.gz" ]] \
    || die "explicit ** hit unexpected path: ${STAR_HITS[0]}"
  for miss in ".assay/evidence/top.tar.gz" ".assay/evidence/mid/deep/deeper.tar.gz" \
              "./.assay/evidence/top.tar.gz" "./.assay/evidence/mid/deep/deeper.tar.gz"; do
    for h in "${STAR_HITS[@]}"; do
      if [[ "${h}" == "${miss}" ]]; then
        die "explicit ** falsely recursive; hit ${miss}"
      fi
    done
  done

  # Real fixture/producer/doc checks above run in both modes. Only synthetic
  # process-runner self-tests below are deferred to the full mutation battery.
  if [[ "${1:-}" != --live-only ]]; then
  # Positive / no-op control: short script exits 0 under the same process-group runner.
  {
    local noop_sh noop_rc
    noop_sh="$(mktemp "${TMPDIR:-/tmp}/2802-noop.XXXXXX")"
    register_junction_temp "${noop_sh}"
    printf '%s\n' '#!/usr/bin/env bash' 'set -euo pipefail' 'echo noop-ok' >"${noop_sh}"
    set +e
    python3 "${pg_runner}" 5 "${glob_scratch}" '{}' bash "${noop_sh}" >/dev/null
    noop_rc=$?
    set -e
    [[ "${noop_rc}" -eq 0 ]] || die "process-group noop control exited ${noop_rc}"
    ok "process-group-noop-control"
  }

  # Mocked ESRCH/EPERM: ESRCH=absence; EPERM=unavailable; members still get KILL.
  python3 - "${pg_runner}" <<'PYMOCK'
import importlib.util
import os
import signal
import sys
from pathlib import Path
from unittest.mock import MagicMock

path = Path(sys.argv[1])
spec = importlib.util.spec_from_file_location("pg_runner", path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

calls = []

def fake_killpg(pgid, sig):
    calls.append((pgid, int(sig)))
    mode = fake_killpg.mode
    if mode == "esrch_on_kill":
        if sig == signal.SIGTERM:
            return None
        if sig == signal.SIGKILL:
            raise ProcessLookupError(3, "No such process")
        raise AssertionError(sig)
    if mode == "eperm_on_kill":
        if sig == signal.SIGTERM:
            return None
        if sig == signal.SIGKILL:
            raise PermissionError(1, "Operation not permitted")
        raise AssertionError(sig)
    if mode == "kill_ok":
        if sig in (signal.SIGTERM, signal.SIGKILL):
            return None
        raise AssertionError(sig)
    raise AssertionError(mode)

os.killpg = fake_killpg
proc = MagicMock()
proc.poll.return_value = -15
proc.wait.return_value = 0

fake_killpg.mode = "esrch_on_kill"
calls.clear()
mod.terminate_process_group(proc, 4242, term_grace_s=0.05, kill_grace_s=0.05)
assert [s for _, s in calls] == [int(signal.SIGTERM), int(signal.SIGKILL)], calls
print("ok    mock-esrch-on-kill-is-absence")

fake_killpg.mode = "eperm_on_kill"
calls.clear()
try:
    mod.terminate_process_group(proc, 4242, term_grace_s=0.05, kill_grace_s=0.05)
except mod.CleanupUnavailable as exc:
    assert "EPERM" in str(exc) and "errno=1" in str(exc), exc
    print("ok    mock-eperm-on-kill-is-unavailable")
else:
    raise SystemExit("eperm_on_kill should raise CleanupUnavailable")

fake_killpg.mode = "kill_ok"
calls.clear()
mod.terminate_process_group(proc, 4242, term_grace_s=0.05, kill_grace_s=0.05)
assert [s for _, s in calls] == [int(signal.SIGTERM), int(signal.SIGKILL)], calls
print("ok    mock-members-present-gets-kill")
PYMOCK


  # RED mocks against the actual child-presence predicate (not kill -0 rc).
  python3 - "${child_presence}" <<'PYPRESMOCK'
import errno
import importlib.util
import os
import sys
from pathlib import Path
from unittest.mock import patch

path = Path(sys.argv[1])
spec = importlib.util.spec_from_file_location("child_presence", path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

# alive
with patch.object(os, "kill", return_value=None):
    assert mod.classify_pid(1) == "alive", mod.classify_pid(1)
print("ok    mock-child-presence-alive")

# ESRCH / ProcessLookupError => absent
with patch.object(os, "kill", side_effect=ProcessLookupError(errno.ESRCH, "No such process")):
    assert mod.classify_pid(1) == "absent"
print("ok    mock-child-presence-esrch-absent")

# EPERM => unavailable (must NOT be treated as absent — weak kill -0 would)
with patch.object(os, "kill", side_effect=PermissionError(errno.EPERM, "Operation not permitted")):
    assert mod.classify_pid(1) == "unavailable"
print("ok    mock-child-presence-eperm-unavailable")

# Other OSError (not ESRCH) => unavailable
with patch.object(os, "kill", side_effect=OSError(errno.EIO, "I/O error")):
    assert mod.classify_pid(1) == "unavailable"
print("ok    mock-child-presence-other-oserror-unavailable")
PYPRESMOCK

  # Verify scratch allocations via allocate_python_scratch:
  # 1. Runs in-shell so register_junction_temp updates caller's JUNCTION_TEMPS and cleanup genuinely removes it
  # 2. Allocations are collision-free under a shared temp parent, even when parent contains literal XXXXXX (GREEN)
  # 3. Legacy non-trailing suffix templates: platform-bound proof on BSD mktemp, not universal invariant
  {
    local probe_parent probe_r1 probe_r2 probe_p1 probe_p2 isolated_scratch isolated_dir legacy_probe

    # Genuine cleanup verification: in-shell execution ensures register_junction_temp updates caller
    (
      JUNCTION_TEMPS=()
      allocate_python_scratch isolated_scratch "2802-cleanup-proof"
      [[ "${#JUNCTION_TEMPS[@]}" -eq 1 ]] \
        || die "allocate_python_scratch failed to register temp directory in caller shell"
      isolated_dir="$(dirname "${isolated_scratch}")"
      : >"${isolated_scratch}"
      [[ -f "${isolated_scratch}" ]] \
        || die "failed to create isolated scratch file"
      cleanup_junction_temps
      [[ ! -d "${isolated_dir}" && ! -f "${isolated_scratch}" ]] \
        || die "cleanup_junction_temps failed to remove allocated scratch directory"
    )

    # Failed allocation verification: explicit return 1, no registration in JUNCTION_TEMPS, no output variable mutation
    (
      JUNCTION_TEMPS=()
      local fail_parent fail_missing fail_out="sentinel" fail_rc=0
      fail_parent="$(mktemp -d "${TMPDIR:-/tmp}/2802-fail-parent.XXXXXX")"
      fail_missing="${fail_parent}/nonexistent-child"
      set +e
      allocate_python_scratch fail_out "2802-fail" "${fail_missing}"
      fail_rc=$?
      set -e
      rmdir "${fail_parent}"
      [[ "${fail_rc}" -eq 1 ]] \
        || die "allocate_python_scratch must return 1 on failed allocation"
      [[ "${#JUNCTION_TEMPS[@]}" -eq 0 ]] \
        || die "failed allocation must not register in JUNCTION_TEMPS"
      [[ "${fail_out}" == "sentinel" ]] \
        || die "failed allocation must not mutate output variable"
    )

    probe_parent="$(mktemp -d "${TMPDIR:-/tmp}/2802-parent-XXXXXX.XXXXXX")"
    register_junction_temp "${probe_parent}"

    # GREEN control: allocations under a parent containing literal XXXXXX must succeed and produce distinct files
    allocate_python_scratch probe_r1 "2802-pg-runner" "${probe_parent}"
    allocate_python_scratch probe_r2 "2802-pg-runner" "${probe_parent}"
    : >"${probe_r1}"
    : >"${probe_r2}"
    [[ -f "${probe_r1}" && -f "${probe_r2}" && "${probe_r1}" != "${probe_r2}" ]] \
      || die "pg_runner scratch helper failed to produce distinct coexisting files"

    allocate_python_scratch probe_p1 "2802-child-presence" "${probe_parent}"
    allocate_python_scratch probe_p2 "2802-child-presence" "${probe_parent}"
    : >"${probe_p1}"
    : >"${probe_p2}"
    [[ -f "${probe_p1}" && -f "${probe_p2}" && "${probe_p1}" != "${probe_p2}" ]] \
      || die "child_presence scratch helper failed to produce distinct coexisting files"

    # Platform-specific defect demonstration:
    # On BSD mktemp (macOS), legacy non-trailing X templates leave literal XXXXXX and collide on second allocation.
    # On GNU mktemp (Linux), --suffix is implied if template does not end in X, so legacy templates expand.
    # Therefore, verify collision conditionally only when literal XXXXXX is retained by the host mktemp.
    legacy_probe="$(mktemp "${probe_parent}/2802-legacy-probe.XXXXXX.py" 2>/dev/null || true)"
    if [[ -n "${legacy_probe}" && "${legacy_probe}" == *'2802-legacy-probe.XXXXXX.py' ]]; then
      ! mktemp "${probe_parent}/2802-legacy-probe.XXXXXX.py" >/dev/null 2>&1 \
        || die "expected BSD mktemp to collide on second allocation of literal XXXXXX.py template"
    fi

    # Verify portable positive coexistence under GNU mktemp when available locally
    if command -v gmktemp >/dev/null 2>&1; then
      (
        local gnu_bin gnu_parent gnu_r1 gnu_r2
        JUNCTION_TEMPS=()
        gnu_bin="$(mktemp -d "${TMPDIR:-/tmp}/2802-gmktemp-bin.XXXXXX")"
        trap 'rm -rf "${gnu_bin}"; cleanup_junction_temps' EXIT
        ln -s "$(command -v gmktemp)" "${gnu_bin}/mktemp"
        PATH="${gnu_bin}:${PATH}"
        gnu_parent="$(mktemp -d "${TMPDIR:-/tmp}/2802-gnu-parent-XXXXXX.XXXXXX")"
        register_junction_temp "${gnu_parent}"
        allocate_python_scratch gnu_r1 "2802-pg-runner" "${gnu_parent}"
        allocate_python_scratch gnu_r2 "2802-pg-runner" "${gnu_parent}"
        : >"${gnu_r1}"
        : >"${gnu_r2}"
        [[ -f "${gnu_r1}" && -f "${gnu_r2}" && "${gnu_r1}" != "${gnu_r2}" ]] \
          || die "allocate_python_scratch failed positive coexistence under GNU mktemp"
        cleanup_junction_temps
        [[ ! -f "${gnu_r1}" && ! -f "${gnu_r2}" && ! -d "${gnu_parent}" ]] \
          || die "cleanup_junction_temps failed under GNU mktemp"
      )
    fi

    ok "scratch-allocations-collision-free"
  }

  # Teardown: signal only the probe-recorded child PID (never rediscover a pgid).
  reap_owned_probe_child() {
    local pid="${1:-}"
    [[ -n "${pid}" && "${pid}" =~ ^[0-9]+$ ]] || return 0
    kill -KILL "${pid}" 2>/dev/null || true
  }

  # Only ESRCH establishes absence; alive or EPERM/other => die (honest unavailable).
  require_child_absent() {
    local pid="$1"
    local context="$2"
    local status rc
    set +e
    status="$(python3 "${child_presence}" "${pid}" 2>/dev/null)"
    rc=$?
    set -e
    status="${status//$'
'/}"
    if [[ "${status}" == "absent" && "${rc}" -eq 0 ]]; then
      return 0
    fi
    if [[ "${status}" == "alive" || "${rc}" -eq 1 ]]; then
      reap_owned_probe_child "${pid}"
      die "${context}: child ${pid} still alive"
    fi
    reap_owned_probe_child "${pid}"
    die "${context}: child ${pid} presence UNAVAILABLE (status=${status:-?} rc=${rc})"
  }

  # Cooperative synthetic child: group TERM/KILL reaps a normal sleep descendant.
  # Without start_new_session+killpg, subprocess.run(timeout=) leaves this child alive.
  probe_cooperative_child() {
    local probe_dir probe_sh child_pid_file probe_rc child_pid probe_err
    probe_dir="$(mktemp -d "${TMPDIR:-/tmp}/2802-pg-child.XXXXXX")"
    register_junction_temp "${probe_dir}"
    child_pid_file="${probe_dir}/child.pid"
    probe_sh="${probe_dir}/parent.sh"
    cat >"${probe_sh}" <<'PROBE'
#!/usr/bin/env bash
set -euo pipefail
pidfile="${1:?}"
# Descendant outside the direct bash argv; must share the new session to be reaped.
sleep 120 &
echo $! >"${pidfile}"
# Parent blocks; wall timeout must kill the process group.
wait
PROBE
    chmod +x "${probe_sh}"
    set +e
    probe_err="${probe_dir}/runner.err"
    python3 "${pg_runner}" 1 "${probe_dir}" '{"ASSAY_PG_TERM_GRACE_S":"0.4","ASSAY_PG_KILL_GRACE_S":"0.4"}' bash "${probe_sh}" "${child_pid_file}" >/dev/null 2>"${probe_err}"
    probe_rc=$?
    set -e
    child_pid=""
    if [[ -f "${child_pid_file}" ]]; then
      child_pid="$(cat "${child_pid_file}" || true)"
    fi
    [[ -n "${child_pid}" && "${child_pid}" =~ ^[0-9]+$ ]] \
      || { reap_owned_probe_child "${child_pid}"; die "synthetic child pid malformed: ${child_pid}"; }
    sleep 0.2
    require_child_absent "${child_pid}" "synthetic child probe"
    # 124 = killpg completed. 125 = EPERM unavailable after TERM wipe (host quirk);
    # only accepted when child absence was ESRCH-proven and stderr says UNAVAILABLE.
    if [[ "${probe_rc}" -eq 124 ]]; then
      :
    elif [[ "${probe_rc}" -eq 125 ]]; then
      grep -Fq "UNAVAILABLE" "${probe_err}" \
        || { reap_owned_probe_child "${child_pid}"; die "rc 125 without UNAVAILABLE: $(cat "${probe_err}")"; }
    else
      reap_owned_probe_child "${child_pid}"
      die "synthetic child probe expected rc 124 or honest 125 (got ${probe_rc})"
    fi
    ok "process-group-kills-synthetic-child"
  }

  # Parent exits on TERM; child ignores TERM — proves KILL escalation is not skipped on leader exit.
  probe_term_ignoring_child() {
    local probe_dir probe_sh child_pid_file probe_rc child_pid
    probe_dir="$(mktemp -d "${TMPDIR:-/tmp}/2802-pg-termign.XXXXXX")"
    register_junction_temp "${probe_dir}"
    child_pid_file="${probe_dir}/child.pid"
    probe_sh="${probe_dir}/parent.sh"
    cat >"${probe_sh}" <<'PROBE'
#!/usr/bin/env bash
set -euo pipefail
pidfile="${1:?}"
# Child ignores SIGTERM and stays in the session; parent exits on TERM (default).
python3 - "${pidfile}" <<'CHILD' &
import os
import signal
import sys
import time

signal.signal(signal.SIGTERM, signal.SIG_IGN)
Path = __import__("pathlib").Path
Path(sys.argv[1]).write_text(str(os.getpid()), encoding="utf-8")
time.sleep(120)
CHILD
# Parent waits; on group SIGTERM parent dies while child survives unless KILL follows.
wait
PROBE
    chmod +x "${probe_sh}"
    set +e
    python3 "${pg_runner}" 1 "${probe_dir}" '{"ASSAY_PG_TERM_GRACE_S":"0.4","ASSAY_PG_KILL_GRACE_S":"0.4"}' bash "${probe_sh}" "${child_pid_file}" >/dev/null 2>&1
    probe_rc=$?
    set -e
    child_pid=""
    if [[ -f "${child_pid_file}" ]]; then
      child_pid="$(cat "${child_pid_file}" || true)"
    fi
    if [[ "${probe_rc}" -ne 124 ]]; then
      reap_owned_probe_child "${child_pid}"
      die "TERM-ignore child probe expected timeout rc 124 (got ${probe_rc})"
    fi
    [[ -n "${child_pid}" && "${child_pid}" =~ ^[0-9]+$ ]] \
      || { reap_owned_probe_child "${child_pid}"; die "TERM-ignore child pid malformed: ${child_pid}"; }
    sleep 0.2
    require_child_absent "${child_pid}" "TERM-ignore child probe"
    ok "process-group-kills-term-ignoring-child"
  }

  # Exercise each actual probe's refusal path without launching a child or sending a signal.
  # A helper-only errno test cannot notice a removed/unreachable require_child_absent call.
  check_probe_acceptance() {
    local probe="$1" acceptance_status expected rc out
    out="$(mktemp "${TMPDIR:-/tmp}/2806-probe-acceptance.XXXXXX")"
    register_junction_temp "${out}"
    for acceptance_status in absent alive unavailable; do
      set +e
      (
        set -e
        # Own only this acceptance invocation's temporary probe files.
        JUNCTION_TEMPS=()
        trap cleanup_junction_temps EXIT
        python3() {
          if [[ "$1" == "${pg_runner}" ]]; then
            # Do not execute the generated parent script; supply its numeric PID record.
            printf '12345\n' >"${@: -1}"
            return 124
          fi
          [[ "$1" == "${child_presence}" ]] || die "unexpected acceptance Python invocation"
          printf '%s\n' "${acceptance_status}"
          case "${acceptance_status}" in
            absent) return 0 ;;
            alive) return 1 ;;
            unavailable) return 2 ;;
          esac
        }
        sleep() { :; }
        reap_owned_probe_child() { :; } # The PID is synthetic: never signal it.
        "${probe}"
      ) >"${out}" 2>&1
      rc=$?
      set -e
      if [[ "${acceptance_status}" == absent ]]; then
        [[ "${rc}" -eq 0 ]] || { cat "${out}" >&2; die "${probe}: absent acceptance failed"; }
        grep -Fq 'ok    process-group-kills-' "${out}" \
          || die "${probe}: absent acceptance did not reach success"
      else
        [[ "${rc}" -eq 1 ]] || die "${probe}: ${acceptance_status} acceptance failed to refuse (rc=${rc})"
        expected='still alive'
        [[ "${acceptance_status}" != unavailable ]] || expected='presence UNAVAILABLE'
        grep -Fq "${expected}" "${out}" \
          || { cat "${out}" >&2; die "${probe}: ${acceptance_status} acceptance lost refusal diagnostic"; }
        if grep -Fq 'ok    process-group-kills-' "${out}"; then
          die "${probe}: ${acceptance_status} acceptance reported cleanup success"
        fi
      fi
      ok "${probe}-${acceptance_status}-acceptance"
    done
  }
  check_probe_acceptance probe_cooperative_child
  check_probe_acceptance probe_term_ignoring_child

  probe_cooperative_child
  probe_term_ignoring_child

  fi

  # Eager cleanup of discover scratches; EXIT trap remains as backstop.
  cleanup_junction_temps
  ok "fixture-discover-default-three-level"
  ok "fixture-discover-explicit-glob-bounded"
  ok "docs-globstar-and-dry-run-qualifiers"

  python3 - "${ROOT}/.pre-commit-config.yaml" <<'PY2'
import re
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
block = None
lines = text.splitlines()
for i, line in enumerate(lines):
    if line.strip() == "- id: assay-action-consumer-pin":
        for j in range(i, min(i + 12, len(lines))):
            s = lines[j].strip()
            if s.startswith("files:"):
                block = s.split("files:", 1)[1].strip()
                break
        break
if not block:
    raise SystemExit("assay-action-consumer-pin files: missing")
rx = re.compile(block)
for path in (
    "scripts/ci/produce-default-discovery-sandbox-evidence.sh",
    "scripts/ci/test-action-discovery-junction.sh",
):
    if not rx.search(path):
        raise SystemExit(f"hook filter does not match {path}: {block}")
print("ok    pre-commit-pin-filter-matches-producer-and-junction")
PY2
}

if [[ "${1:-}" == "--contract-only" || "${1:-}" == "--live-only" ]]; then
  check_explicit_glob_and_pin_filter "${1:-}"
  echo "action discovery junction contract: PASS"
  exit 0
fi


# --- Retained mutations (must RED); all under mktemp — caller bytes untouched ---
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/2778-junction.XXXXXX")"
cleanup_scratch() { cleanup_junction_temps; rm -rf "${SCRATCH}"; }
trap cleanup_scratch EXIT

CALLER_WF="${ROOT}/.github/workflows/action-v2-test.yml"
CALLER_PROD="${ROOT}/scripts/ci/produce-default-discovery-sandbox-evidence.sh"
CALLER_WF_HASH="$(sha256sum "${CALLER_WF}" | awk '{print $1}')"
CALLER_PROD_HASH="$(sha256sum "${CALLER_PROD}" | awk '{print $1}')"

expect_red() {
  local name="$1"
  if ASSAY_JUNCTION_WORKFLOW="${SCRATCH}/wf.yml" \
     ASSAY_JUNCTION_PRODUCER="${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh" \
     bash "$0" --contract-only >"${SCRATCH}/${name}.out" 2>&1; then
    die "mutation ${name} stayed green (see ${SCRATCH}/${name}.out)"
  fi
  ok "mutation-${name}-red"
}

# Baseline copies for each mutation
seed_scratch() {
  # Mini repo layout so owned producer ROOT=.../repo still finds fixtures.
  rm -rf "${SCRATCH}/repo"
  mkdir -p "${SCRATCH}/repo/scripts/ci/fixtures/assay-action-pin"
  cp "${CALLER_WF}" "${SCRATCH}/wf.yml"
  cp "${CALLER_PROD}" "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh"
  cp "${ROOT}/scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd"     "${SCRATCH}/repo/scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd"
  chmod +x "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh"
}

seed_scratch
# control: scratch copies must PASS
if ! ASSAY_JUNCTION_WORKFLOW="${SCRATCH}/wf.yml" \
     ASSAY_JUNCTION_PRODUCER="${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh" \
     bash "$0" --contract-only >"${SCRATCH}/control.out" 2>&1; then
  cat "${SCRATCH}/control.out" >&2
  die "scratch control stayed red"
fi
ok "scratch-control-pass"

# 1) job-level if: false
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "  default-discovery-sandbox-junction:\n"
if needle not in text:
    raise SystemExit("junction job needle missing")
wf.write_text(text.replace(needle, needle + "    if: ${{ false }}\n", 1), encoding="utf-8")
PY
expect_red "job-if-false"

# 1b) job-level continue-on-error: true (must refuse; step-level COE rules unchanged)
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "  default-discovery-sandbox-junction:\n"
if needle not in text:
    raise SystemExit("junction job needle missing")
wf.write_text(text.replace(needle, needle + "    continue-on-error: true\n", 1), encoding="utf-8")
PY
expect_red "job-continue-on-error-true"

# 2) producer step if: false
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Produce evidence with published remediation recipe\n"
if needle not in text:
    raise SystemExit("producer needle missing")
wf.write_text(text.replace(needle, needle + "        if: ${{ false }}\n", 1), encoding="utf-8")
PY
expect_red "producer-if-false"

# 3) assertion step if: false
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Assert verified discovery and nonempty index digest\n"
if needle not in text:
    raise SystemExit("assertion needle missing")
wf.write_text(text.replace(needle, needle + "        if: ${{ false }}\n", 1), encoding="utf-8")
PY
expect_red "assertion-if-false"

# 4) comment out active recipe invoke in owned producer (substring remains)
seed_scratch
python3 - "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
text = p.read_text(encoding="utf-8")
old = 'bash -c "$(cat "${ROOT}/scripts/ci/fixtures/assay-action-pin/remediation_recipe.cmd")"'
if old not in text:
    raise SystemExit("recipe invoke needle missing in producer")
p.write_text(text.replace(old, '# ' + old, 1), encoding="utf-8")
PY
expect_red "producer-recipe-commented"

# 5) continue-on-error as string "true" on junction review
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Review with required default discovery\n        id: review\n"
if needle not in text:
    raise SystemExit("review needle missing")
wf.write_text(
    text.replace(needle, needle + '        continue-on-error: "true"\n', 1),
    encoding="utf-8",
)
PY
expect_red "review-continue-on-error-string"

# 6) early exit 0 after set -euo in owned producer
seed_scratch
python3 - "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
text = p.read_text(encoding="utf-8")
needle = "set -euo pipefail\n"
if needle not in text:
    raise SystemExit("set -euo needle missing")
p.write_text(text.replace(needle, needle + "exit 0\n", 1), encoding="utf-8")
PY
expect_red "producer-early-exit-0"

# 7) non-executed junction assertion: exit 0 before real checks
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "          set -euo pipefail\n          test \"${EVIDENCE_STATE}\" = \"verified\"\n"
if needle not in text:
    raise SystemExit("assertion set -euo needle missing")
wf.write_text(
    text.replace(
        needle,
        "          set -euo pipefail\n          exit 0\n          test \"${EVIDENCE_STATE}\" = \"verified\"\n",
        1,
    ),
    encoding="utf-8",
)
PY
expect_red "assertion-early-exit-0"

# 7b) counts step: exit 0 before the comparison
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "          set -euo pipefail\n          command -v jq >/dev/null || { echo \"::error::jq is not on PATH; the counts cannot"
if text.count(needle) != 1:
    raise SystemExit("counts set -euo needle missing")
wf.write_text(text.replace(needle, needle.replace("pipefail\n", "pipefail\n          exit 0\n")), encoding="utf-8")
PY
expect_red "counts-early-exit-0"

# 7c) counts step: finding control dropped (0 == 0 would pass for an Action that counts nothing)
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "          test \"$((cli_errors + cli_warnings))\" -ge 1\n"
if text.count(needle) != 1:
    raise SystemExit("counts finding-control needle missing")
wf.write_text(text.replace(needle, ""), encoding="utf-8")
PY
expect_red "counts-finding-control-dropped"

# 7d) counts step: warning count read from a literal instead of the review step
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "          FINDINGS_WARN: ${{ steps.review.outputs.findings_warn }}\n"
if text.count(needle) != 1:
    raise SystemExit("counts env needle missing")
wf.write_text(text.replace(needle, '          FINDINGS_WARN: "1"\n'), encoding="utf-8")
PY
expect_red "counts-literal-warning-count"

# 7e) counts step: if: false
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Assert the published counts equal the CLI report\n"
if text.count(needle) != 1:
    raise SystemExit("counts step needle missing")
wf.write_text(text.replace(needle, needle + "        if: false\n"), encoding="utf-8")
PY
expect_red "counts-step-if-false"

# 7f) counts step removed
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Assert the published counts equal the CLI report\n"
if text.count(needle) != 1:
    raise SystemExit("counts step needle missing")
wf.write_text(text.replace(needle, "      - name: Print the published counts\n"), encoding="utf-8")
PY
expect_red "counts-step-removed"

# 7g) a second step that also claims id: review
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      # The sandbox bundle carries a finding, so an Action that counts nothing fails here.\n"
if text.count(needle) != 1:
    raise SystemExit("counts comment needle missing")
wf.write_text(text.replace(needle, "      - name: Decoy\n        id: review\n        run: 'true'\n\n" + needle), encoding="utf-8")
PY
expect_red "counts-second-review-id"

# 7h) job-level defaults move the counts step's directory
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "  default-discovery-sandbox-junction:\n    name: Default discovery (nested sandbox recipe)\n"
if text.count(needle) != 1:
    raise SystemExit("junction job needle missing")
wf.write_text(text.replace(needle, needle + "    defaults:\n      run:\n        working-directory: /tmp\n"), encoding="utf-8")
PY
expect_red "counts-job-defaults"

# 7i) job-level env beside the counts step
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "  default-discovery-sandbox-junction:\n    name: Default discovery (nested sandbox recipe)\n"
if text.count(needle) != 1:
    raise SystemExit("junction job needle missing")
wf.write_text(text.replace(needle, needle + "    env:\n      FINDINGS_WARN: '1'\n"), encoding="utf-8")
PY
expect_red "counts-job-env"

# 7j) workflow-level defaults
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "\njobs:\n"
if text.count(needle) != 1:
    raise SystemExit("jobs needle missing")
wf.write_text(text.replace(needle, "\ndefaults:\n  run:\n    shell: sh\n\njobs:\n"), encoding="utf-8")
PY
expect_red "counts-workflow-defaults"

# 7k) a repeated run: key in the counts step, the harmless one first (the loader keeps the last)
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "          FINDINGS_WARN: ${{ steps.review.outputs.findings_warn }}\n        run: |\n"
if text.count(needle) != 1:
    raise SystemExit("counts run needle missing")
wf.write_text(text.replace(needle, needle.replace("        run: |\n", "        run: exit 0\n        run: |\n")), encoding="utf-8")
PY
expect_red "counts-repeated-run-key"

# 7l) the summary check dropped: a report without a summary would stop the step without a word
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
lines = [line for line in text.splitlines(keepends=True) if "The CLI report carries no summary" not in line]
if len(lines) != len(text.splitlines()) - 1:
    raise SystemExit("summary-check needle missing")
wf.write_text("".join(lines), encoding="utf-8")
PY
expect_red "counts-summary-check-dropped"

# 7m) rules-not-run job. Each variant must be refused by the guard named beside it: a red run for
# another reason (a broken needle, the scratch layout) would prove nothing about that guard.
expect_red_with() { # <name> <text the refusal must carry>
  local name="$1" want="$2"
  expect_red "${name}"
  grep -Fq -- "${want}" "${SCRATCH}/${name}.out" \
    || die "mutation ${name} was refused for another reason than '${want}' (see ${SCRATCH}/${name}.out)"
}
# Replaces exactly one occurrence of <old> in the scratch workflow; a needle that matches zero or
# several times stops the run instead of leaving the workflow as it was.
mutate_wf() { # <old> <new>
  OLD="$1" NEW="$2" python3 - "${SCRATCH}/wf.yml" <<'PY'
import os, sys
from pathlib import Path
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
old, new = os.environ["OLD"], os.environ["NEW"]
if text.count(old) != 1:
    raise SystemExit(f"needle must occur once, occurs {text.count(old)} times: {old!r}")
wf.write_text(text.replace(old, new), encoding="utf-8")
PY
}
# The failing pack gate cannot be skipped, replaced by a no-op, or confused with load failure.
for variant in removed skip-job skip-review no-gate wrong-pack skip-assert ignore-assert inert-shell wrong-outcome wrong-status early-exit; do
  seed_scratch
  python3 - "${SCRATCH}/wf.yml" "${variant}" <<'PYM'
import sys
from pathlib import Path
p = Path(sys.argv[1])
s = p.read_text()
start = s.index("  pack-gate-failure:\n")
prefix, job = s[:start], s[start:]
variant = sys.argv[2]
changes = {
    "removed": ("  pack-gate-failure:", "  pack-gate-disabled:"),
    "skip-job": ("    name: Pack finding trips the gate", "    if: false\n    name: Pack finding trips the gate"),
    "skip-review": ("        id: gate_review", "        if: false\n        id: gate_review"),
    "no-gate": ("          fail_on: warning", "          fail_on: none"),
    "wrong-pack": ("          pack: ./gate-pack.yaml", "          pack: ./missing-pack.yaml"),
    "skip-assert": ("      - name: Assert pack finding fails both gates", "      - if: false\n        name: Assert pack finding fails both gates"),
    "ignore-assert": ("      - name: Assert pack finding fails both gates", "      - continue-on-error: true\n        name: Assert pack finding fails both gates"),
    "inert-shell": ("      - name: Assert pack finding fails both gates\n        shell: bash", "      - name: Assert pack finding fails both gates\n        shell: cat {0}"),
    "wrong-outcome": ("${{ steps.gate_review.outcome }}", "${{ steps.gate_review.conclusion }}"),
    "wrong-status": ('test "${PACK_STATUS}" = "success"', 'test "${PACK_STATUS}" = "invalid_pack"'),
    "early-exit": ('          command -v jq >/dev/null', '          exit 0\n          command -v jq >/dev/null'),
}
a, b = changes[variant]
assert job.count(a) == 1, variant
p.write_text(prefix + job.replace(a, b))
PYM
  if [[ "${variant}" == removed ]]; then
    expect_red_with "pack-gate-${variant}" "missing pack-gate-failure job"
  else
    expect_red_with "pack-gate-${variant}" "pack-gate-failure job must match the exact contract"
  fi
done

NR_JOB=$'  pack-rules-not-run:\n'
NR_ASSERT=$'      - name: Assert the published rules-not-run count equals the CLI report\n'
NR_REVIEW=$'      - name: Review with the pack\n        id: pack_review\n'
NR_ASSERT_REFUSAL="step 'Assert the published rules-not-run count equals the CLI report' must match"
NR_REVIEW_REFUSAL="step 'Review with the pack' must match"
NR_KEYS_REFUSAL="pack-rules-not-run job keys must be exactly"

seed_scratch
mutate_wf "${NR_JOB}" $'  pack-rules-printed:\n'
expect_red_with "not-run-job-removed" "missing pack-rules-not-run job"

seed_scratch
mutate_wf "${NR_JOB}" "${NR_JOB}"$'    if: ${{ false }}\n'
expect_red_with "not-run-job-if-false" "${NR_KEYS_REFUSAL}"

seed_scratch
mutate_wf "${NR_JOB}" "${NR_JOB}"$'    continue-on-error: true\n'
expect_red_with "not-run-job-continue-on-error" "${NR_KEYS_REFUSAL}"

seed_scratch
mutate_wf "${NR_JOB}" "${NR_JOB}"$'    env:\n      PACK_RULES_NOT_RUN: "1"\n'
expect_red_with "not-run-job-env" "${NR_KEYS_REFUSAL}"

seed_scratch
mutate_wf $'          set -euo pipefail\n          command -v jq >/dev/null || { echo "::error::jq is not on PATH; the count cannot' \
  $'          set -euo pipefail\n          exit 0\n          command -v jq >/dev/null || { echo "::error::jq is not on PATH; the count cannot'
expect_red_with "not-run-assert-early-exit-0" "${NR_ASSERT_REFUSAL}"

# Without the control, a CLI that names no rule and an Action that reads no list agree on 0.
seed_scratch
mutate_wf $'          test "${cli_not_run}" -ge 1\n' ""
expect_red_with "not-run-positive-control-dropped" "${NR_ASSERT_REFUSAL}"

seed_scratch
mutate_wf $'          PACK_RULES_NOT_RUN: ${{ steps.pack_review.outputs.pack_rules_not_run }}\n' \
  $'          PACK_RULES_NOT_RUN: "1"\n'
expect_red_with "not-run-literal-count" "${NR_ASSERT_REFUSAL}"

seed_scratch
mutate_wf "${NR_ASSERT}" "${NR_ASSERT}"$'        if: false\n'
expect_red_with "not-run-assert-if-false" "${NR_ASSERT_REFUSAL}"

seed_scratch
mutate_wf $'          test "${PACK_RULES_NOT_RUN}" = "${cli_not_run}"\n' \
  $'          test "${PACK_RULES_NOT_RUN}" = "${cli_not_run}" || true\n'
expect_red_with "not-run-comparison-or-true" "${NR_ASSERT_REFUSAL}"

seed_scratch
mutate_wf $'--pack ./rules-not-run-pack.yaml .assay/evidence/test-bundle.tar.gz)"\n' \
  $'--pack eu-ai-act-baseline .assay/evidence/test-bundle.tar.gz)"\n'
expect_red_with "not-run-oracle-other-pack" "${NR_ASSERT_REFUSAL}"

seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
lines = [line for line in text.splitlines(keepends=True) if "carries no list of rules it did not run" not in line]
if len(lines) != len(text.splitlines()) - 1:
    raise SystemExit("list-check needle missing")
wf.write_text("".join(lines), encoding="utf-8")
PY
expect_red_with "not-run-list-check-dropped" "${NR_ASSERT_REFUSAL}"

# Every rule runnable: the CLI then reports an empty list and the comparison is 0 against 0.
seed_scratch
mutate_wf $'              type: not_a_check_type\n' $'              type: event_count\n'
expect_red_with "not-run-pack-all-rules-runnable" "step 'Create a pack with one rule the engine cannot run' must match"

seed_scratch
mutate_wf $'          pack: ./rules-not-run-pack.yaml\n' ""
expect_red_with "not-run-review-without-pack" "${NR_REVIEW_REFUSAL}"

seed_scratch
mutate_wf "${NR_REVIEW}" "${NR_REVIEW}"$'        continue-on-error: true\n'
expect_red_with "not-run-review-continue-on-error" "${NR_REVIEW_REFUSAL}"

# The review step must run the pin, not a commit written beside it.
seed_scratch
mutate_wf "${NR_REVIEW}"$'        uses: Rul1an/assay-action@'"${PIN}"$'\n' \
  "${NR_REVIEW}"$'        uses: Rul1an/assay-action@0000000000000000000000000000000000000000\n'
expect_red_with "not-run-review-other-commit" "${NR_REVIEW_REFUSAL}"

# A missing jq must be named, in both comparing steps: without the line the step blames the report.
seed_scratch
mutate_wf $'          command -v jq >/dev/null || { echo "::error::jq is not on PATH; the count cannot be compared"; exit 1; }\n' ""
expect_red_with "not-run-jq-check-dropped" "${NR_ASSERT_REFUSAL}"

seed_scratch
mutate_wf $'          command -v jq >/dev/null || { echo "::error::jq is not on PATH; the counts cannot be compared"; exit 1; }\n' ""
expect_red_with "counts-jq-check-dropped" "junction counts run body must match exact effective contract"

# With fail_on none the Action never runs its pack gate.
seed_scratch
mutate_wf $'          fail_on: error\n          pack: ./rules-not-run-pack.yaml\n' $'          fail_on: none\n          pack: ./rules-not-run-pack.yaml\n'
expect_red_with "not-run-review-gate-off" "${NR_REVIEW_REFUSAL}"

seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
lines = [line for line in text.splitlines(keepends=True) if "The CLI gate at error fails on this pack" not in line]
if len(lines) != len(text.splitlines()) - 1:
    raise SystemExit("gate-line needle missing")
wf.write_text("".join(lines), encoding="utf-8")
PY
expect_red_with "not-run-cli-gate-dropped" "${NR_ASSERT_REFUSAL}"

# Edits inside the job only: its install steps and header repeat text that other jobs carry too.
mutate_not_run_job() { # <old> <new>, first occurrence after the job key
  OLD="$1" NEW="$2" python3 - "${SCRATCH}/wf.yml" <<'PY'
import os, sys
from pathlib import Path
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
key = "  pack-rules-not-run:\n"
if text.count(key) != 1:
    raise SystemExit("job key must occur once")
head, tail = text.split(key)
old, new = os.environ["OLD"], os.environ["NEW"]
if old not in tail:
    raise SystemExit(f"needle missing in the job: {old!r}")
wf.write_text(head + key + tail.replace(old, new, 1), encoding="utf-8")
PY
}

seed_scratch
mutate_not_run_job $'    runs-on: ubuntu-24.04\n' $'    runs-on: self-hosted\n'
expect_red_with "not-run-runs-on-other" "pack-rules-not-run job must run on ubuntu-24.04"

seed_scratch
mutate_not_run_job $'      security-events: write\n' $'      security-events: write\n      actions: write\n'
expect_red_with "not-run-permissions-widened" "pack-rules-not-run job permissions must be exactly"

NR_INSTALL_REFUSAL="pack-rules-not-run install steps must equal the install steps"
seed_scratch
mutate_not_run_job $'      - name: Install CLI artifact\n' $'      - name: Install CLI artifact\n        continue-on-error: true\n'
expect_red_with "not-run-install-continue-on-error" "${NR_INSTALL_REFUSAL}"

seed_scratch
mutate_not_run_job $'/target/release" >> "$GITHUB_PATH"\n' $'/target/debug" >> "$GITHUB_PATH"\n'
expect_red_with "not-run-install-other-path" "${NR_INSTALL_REFUSAL}"

seed_scratch
mutate_not_run_job $'      - name: Setup evidence directory with fixture\n' \
  $'      - name: Shadow the CLI\n        run: echo "${{ github.workspace }}/shim" >> "$GITHUB_PATH"\n\n      - name: Setup evidence directory with fixture\n'
expect_red_with "not-run-install-extra-path-step" "${NR_INSTALL_REFUSAL}"

seed_scratch
mutate_wf "${NR_ASSERT}" $'      - name: Review again without the pack\n        uses: Rul1an/assay-action@'"${PIN}"$'\n\n'"${NR_ASSERT}"
expect_red_with "not-run-second-action-step" "step 'Setup evidence directory with fixture' must match"

seed_scratch
mutate_wf $'      - name: Setup evidence directory with fixture\n        shell: bash\n' \
  $'      - name: Review before the pack exists\n        uses: Rul1an/assay-action@'"${PIN}"$'\n\n      - name: Setup evidence directory with fixture\n        shell: bash\n'
expect_red_with "not-run-action-among-install-steps" "pack-rules-not-run must run the Action once"

# 8) required-absent assertion early exit 0 (regex would still see failure compare)
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Assert required mode fails without bundles\n        shell: bash\n        env:\n          STEP_OUTCOME: ${{ steps.review.outcome }}\n          EVIDENCE_STATE: ${{ steps.review.outputs.evidence_state }}\n        run: |\n          set -euo pipefail\n"
if needle not in text:
    raise SystemExit("required-absent assertion needle missing")
wf.write_text(
    text.replace(
        needle,
        needle.replace(
            "          set -euo pipefail\n",
            "          set -euo pipefail\n          exit 0\n",
            1,
        ),
        1,
    ),
    encoding="utf-8",
)
PY
expect_red "required-absent-assertion-early-exit-0"

# 9) corrupt assertion early exit 0
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
needle = "      - name: Assert corrupted bundle is refused\n        shell: bash\n        env:\n          STEP_OUTCOME: ${{ steps.review.outcome }}\n          EVIDENCE_STATE: ${{ steps.review.outputs.evidence_state }}\n          VERIFIED: ${{ steps.review.outputs.verified }}\n        run: |\n          set -euo pipefail\n"
if needle not in text:
    raise SystemExit("corrupt assertion needle missing")
wf.write_text(
    text.replace(
        needle,
        needle.replace(
            "          set -euo pipefail\n",
            "          set -euo pipefail\n          exit 0\n",
            1,
        ),
        1,
    ),
    encoding="utf-8",
)
PY
expect_red "corrupt-assertion-early-exit-0"

# 10) negative assertion: words only, no real outcome env binding
seed_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
wf = Path(sys.argv[1])
text = wf.read_text(encoding="utf-8")
# Weaken required-no-bundles-fails assertion: drop env binding, keep words
old = """      - name: Assert required mode fails without bundles
        shell: bash
        env:
          STEP_OUTCOME: ${{ steps.review.outcome }}
          EVIDENCE_STATE: ${{ steps.review.outputs.evidence_state }}
        run: |
          set -euo pipefail
          if [ "${STEP_OUTCOME}" != "failure" ]; then
            echo "ERROR: expected required mode with zero bundles to fail"
            exit 1
          fi
          if [ "${EVIDENCE_STATE}" = "verified" ]; then
            echo "ERROR: zero bundles must not report verified"
            exit 1
          fi
"""
new = """      - name: Assert required mode fails without bundles
        shell: bash
        run: |
          set -euo pipefail
          echo "checking outcome failure mode"
          true
"""
if old not in text:
    raise SystemExit("required-no-bundles assertion block missing")
wf.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
expect_red "weak-outcome-words-only"

# --- Fixture discovery execution mutations (M1/M5 + doc/path deletion) ---
seed_fixture_scratch() {
  rm -rf "${SCRATCH}/fixture"
  mkdir -p "${SCRATCH}/fixture"
  cp "${ROOT}/scripts/ci/fixtures/assay-action-pin/action.yml" "${SCRATCH}/fixture/action.yml"
  cp "${ROOT}/scripts/ci/fixtures/assay-action-pin/PROVENANCE" "${SCRATCH}/fixture/PROVENANCE"
  cp "${DOC}" "${SCRATCH}/fixture/github-action.md"
  cp "${CALLER_WF}" "${SCRATCH}/wf.yml"
  mkdir -p "${SCRATCH}/repo/scripts/ci"
  cp "${CALLER_PROD}" "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh"
  chmod +x "${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh"
}

coord_fixture_sha() {
  local dig
  dig="$(sha256sum "${SCRATCH}/fixture/action.yml" | awk '{print $1}')"
  python3 - "${SCRATCH}/fixture/PROVENANCE" "${dig}" <<'PYSHA'
from pathlib import Path
import sys
path, dig = Path(sys.argv[1]), sys.argv[2]
lines = []
for line in path.read_text().splitlines(True):
    if line.startswith("sha256="):
        lines.append(f"sha256={dig}\n")
    else:
        lines.append(line)
path.write_text("".join(lines))
PYSHA
}

expect_red_fixture() {
  local name="$1"
  if ASSAY_JUNCTION_WORKFLOW="${SCRATCH}/wf.yml" \
     ASSAY_JUNCTION_PRODUCER="${SCRATCH}/repo/scripts/ci/produce-default-discovery-sandbox-evidence.sh" \
     ASSAY_JUNCTION_ACTION_YML="${SCRATCH}/fixture/action.yml" \
     ASSAY_JUNCTION_DOC="${SCRATCH}/fixture/github-action.md" \
     bash "$0" --contract-only >"${SCRATCH}/${name}.out" 2>&1; then
    die "mutation ${name} stayed green (see ${SCRATCH}/${name}.out)"
  fi
  ok "mutation-${name}-red"
}

# M1: fixture gains shopt -s globstar (+ coordinated PROVENANCE)
seed_fixture_scratch
python3 - "${SCRATCH}/fixture/action.yml" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
needle = "          # Glob expansion: use compgen for safe pattern matching\n"
insert = needle + "          shopt -s globstar\n"
if needle not in text:
    raise SystemExit("M1 needle missing")
path.write_text(text.replace(needle, insert, 1), encoding="utf-8")
PY
coord_fixture_sha
expect_red_fixture "fixture-globstar-enabled"

# M5: fixture find gains -maxdepth 3 (+ coordinated PROVENANCE)
seed_fixture_scratch
python3 - "${SCRATCH}/fixture/action.yml" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = "find . \\( -path './.assay/evidence/*.tar.gz' -o -path './evidence/*.tar.gz' \\) -type f"
new = "find . -maxdepth 3 \\( -path './.assay/evidence/*.tar.gz' -o -path './evidence/*.tar.gz' \\) -type f"
if old not in text:
    raise SystemExit("M5 find needle missing")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
coord_fixture_sha
expect_red_fixture "fixture-find-maxdepth"

# Removal of effective default find command must bite
seed_fixture_scratch
python3 - "${SCRATCH}/fixture/action.yml" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = "          find . \\( -path './.assay/evidence/*.tar.gz' -o -path './evidence/*.tar.gz' \\) -type f 2>/dev/null >> \"$RAW\"\n"
new = "          # find removed by mutation\n          true\n"
if old not in text:
    raise SystemExit("find removal needle missing")
path.write_text(text.replace(old, new, 1), encoding="utf-8")
PY
coord_fixture_sha
expect_red_fixture "fixture-find-removed"

# Docs: delete globstar qualifier paragraph
seed_fixture_scratch
python3 - "${SCRATCH}/fixture/github-action.md" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = (
    "An explicit `bundles:` value is expanded with Bash `compgen -G` and does **not**\n"
    "enable `globstar`. A pattern like `.assay/evidence/**/*.tar.gz` therefore does\n"
    "**not** mean arbitrary-depth recursion: without `globstar`, `**` selects about\n"
    "one intermediate directory level (for example `.assay/evidence/mid/*.tar.gz`),\n"
    "misses top-level `.assay/evidence/*.tar.gz`, and misses deeper trees such as\n"
    "`.assay/evidence/mid/deep/*.tar.gz`. Do not copy a `**` example expecting full\n"
    "recursion; omit `bundles` instead.\n"
)
if old not in text:
    raise SystemExit("globstar doc paragraph missing")
path.write_text(text.replace(old, "", 1), encoding="utf-8")
PY
expect_red_fixture "docs-globstar-paragraph-deleted"

# Docs: delete the started-program-only dry-run qualification
seed_fixture_scratch
python3 - "${SCRATCH}/fixture/github-action.md" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = (
    "\nThat recipe attests which program the sandbox started, not its effects and not that a test suite\n"
    "passed.\n"
)
if old not in text:
    raise SystemExit("dry-run qualification missing")
path.write_text(text.replace(old, "\n", 1), encoding="utf-8")
PY
expect_red_fixture "docs-dry-run-qualifier-deleted"

# Workflow paths: drop producer entry
seed_fixture_scratch
python3 - "${SCRATCH}/wf.yml" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = "      - 'scripts/ci/produce-default-discovery-sandbox-evidence.sh'\n"
if old not in text:
    raise SystemExit("producer path entry missing")
path.write_text(text.replace(old, "", 1), encoding="utf-8")
PY
expect_red_fixture "workflow-producer-path-deleted"

# Caller bytes must be unchanged even after mutations / interruption path
AFTER_WF_HASH="$(sha256sum "${CALLER_WF}" | awk '{print $1}')"
AFTER_PROD_HASH="$(sha256sum "${CALLER_PROD}" | awk '{print $1}')"
[[ "${AFTER_WF_HASH}" == "${CALLER_WF_HASH}" ]] || die "caller workflow bytes changed during mutations"
[[ "${AFTER_PROD_HASH}" == "${CALLER_PROD_HASH}" ]] || die "caller producer bytes changed during mutations"
ok "caller-bytes-unchanged"

trap - EXIT
cleanup_scratch

check_explicit_glob_and_pin_filter
echo "action discovery junction contract: PASS"
