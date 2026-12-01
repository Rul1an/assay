#!/usr/bin/env python3
"""Run the drift report's real fetch steps against synthetic upstreams; never touch the network.

The workflow is parsed with Ruby Psych (aliases refused), not matched as text. Each fetch step's
own `run` script executes under the shell GitHub gives that step, with fake `curl`, `gh` and `npm`
first on PATH and an environment built from scratch, so a developer's own token cannot leak in.

Three properties are checked, each in its own test:

- a GitHub API lookup presents the job token. Unauthenticated calls share a per-IP rate limit;
  run 46386965462 (30 Nov 2026) lost both lookups that way and could not say why;
- a failed fetch writes ok=false, leaves the step green for the report step to judge, and keeps
  the failure reason in the step log instead of discarding it;
- the report names the latest semconv release next to the pinned commit, and a failed release
  lookup counts as an operational failure. The pin is a commit, and the first release
  (v0.1.0, 21 Nov 2026) renamed an attribute the ingest reads while the report showed only the
  newest commit on main.
"""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github/workflows/otel_mcp_fixture_drift.yml"
JOB = "check-drift"
TOKEN = "synthetic-job-token-7d3c"
LOCK_OUTPUTS = {
    "locked_sdk_pkg": "@synthetic/sdk",
    "locked_exporter_pkg": "@synthetic/exporter",
    "proto_tag": "v0.0.0-synthetic",
    "semconv_commit": "0" * 40,
}
FETCH_STEPS = ("latest", "proto_pin", "proto_latest", "semconv_pin", "semconv_latest", "semconv_release")
UPSTREAM_TAG = "v9.9.9-synthetic"
UPSTREAM_SHA = "a" * 40
API_STEPS = {
    "proto_latest": ("tag", UPSTREAM_TAG),
    "semconv_latest": ("commit", UPSTREAM_SHA),
    "semconv_release": ("tag", UPSTREAM_TAG),
}
SUMMARY_STEP = "summary"
SEMCONV_RELEASE_TAG = "v0.1.0-synthetic"
# Step outputs a fully successful run hands the report step.
HEALTHY_OUTPUTS = {
    "lock": {"locked_sdk": "1.2.3", "locked_exporter": "1.2.3", "proto_tag": UPSTREAM_TAG,
             "semconv_commit": "0" * 40},
    "latest": {"ok": "true", "sdk": "1.2.3", "exporter": "1.2.3"},
    "proto_pin": {"ok": "true", "drift": "false"},
    "proto_latest": {"ok": "true", "tag": UPSTREAM_TAG},
    "semconv_pin": {"ok": "true", "drift": "false"},
    "semconv_latest": {"ok": "true", "commit": UPSTREAM_SHA},
    "semconv_release": {"ok": "true", "tag": SEMCONV_RELEASE_TAG},
}
# GitHub's shell for a `run` step: unqualified on Linux, or an explicit `shell: bash`.
SHELLS = {None: ["bash", "-e"], "bash": ["bash", "--noprofile", "--norc", "-eo", "pipefail"]}
EXPRESSION = re.compile(r"\$\{\{\s*(.*?)\s*\}\}")
LOAD_WORKFLOW = "print JSON.generate(YAML.safe_load(File.read(ARGV[0]), aliases: false))"

FAKE = r'''#!{python}
import json, os, subprocess, sys

tool = os.path.basename(sys.argv[0])
argv = sys.argv[1:]
with open(os.environ["FAKE_LOG"]) as log:
    index = sum(1 for _ in log)
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps({{"tool": tool, "argv": argv, "gh_token": os.environ.get("GH_TOKEN")}}) + "\n")
fail = os.environ["FAKE_MODE"] == "fail"
# Each call fails with its own reason, so one surviving reason cannot stand in for another.
reason = f"synthetic-reason-{{tool}}-{{index}}"


def api_body(path):
    if path.endswith("/releases/latest"):
        return json.dumps({{"tag_name": "{tag}"}})
    if "/commits/" in path:
        return json.dumps({{"sha": "{sha}"}})
    return "{{}}"


if tool == "curl":
    url = next((a for a in argv if a.startswith(("http://", "https://"))), "")
    if fail:
        sys.stderr.write(f"curl: (22) The requested URL returned error: 403 {{reason}}\n")
        sys.exit(22)
    if url.startswith("https://api.github.com/"):
        print(api_body(url[len("https://api.github.com/"):]))
    else:
        print("synthetic upstream bytes")
elif tool == "gh":
    if argv[:1] != ["api"] or len(argv) < 2:
        sys.stderr.write("fake gh: only `gh api PATH [--jq FILTER]` is modelled\n")
        sys.exit(64)
    if not (os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")):
        sys.stderr.write("gh: To use GitHub CLI in a GitHub Actions workflow, set the GH_TOKEN environment variable.\n")
        sys.exit(4)
    if fail:
        sys.stderr.write(f"gh: API rate limit exceeded {{reason}} (HTTP 403)\n")
        sys.exit(1)
    body = api_body(argv[1])
    if "--jq" in argv:
        query = argv[argv.index("--jq") + 1]
        body = subprocess.run(["{jq}", "-r", query], input=body, capture_output=True, text=True, check=True).stdout
    sys.stdout.write(body if body.endswith("\n") else body + "\n")
elif tool == "npm":
    if fail:
        # Real npm prints nothing at all under --silent, so a silenced failure has no reason to keep.
        if "--silent" not in argv:
            sys.stderr.write(f"npm error code E404 {{reason}}\n")
        sys.exit(1)
    print("1.2.3")
else:
    sys.exit(70)
'''


def load_steps():
    ruby = shutil.which("ruby")
    if ruby is None:
        raise SystemExit("ruby is required: the workflow is parsed with Psych, never matched as text")
    parsed = subprocess.run([ruby, "-ryaml", "-rjson", "-e", LOAD_WORKFLOW, str(WORKFLOW)],
                            capture_output=True, text=True, check=True)
    steps = {}
    for step in json.loads(parsed.stdout)["jobs"][JOB]["steps"]:
        if "id" in step:
            if step["id"] in steps:
                raise SystemExit(f"duplicate step id {step['id']!r}")
            steps[step["id"]] = step
    missing = [name for name in (*FETCH_STEPS, SUMMARY_STEP) if name not in steps]
    if missing:
        raise SystemExit(f"fetch steps missing from {JOB}: {missing}")
    return steps


def substitute(text, allow_token):
    def resolve(match):
        expression = match.group(1)
        lock = re.fullmatch(r"steps\.lock\.outputs\.(\w+)", expression)
        if lock:
            return LOCK_OUTPUTS[lock.group(1)]
        if allow_token and expression == "github.token":
            return TOKEN
        raise AssertionError(f"expression the harness does not model: {expression!r}")
    return EXPRESSION.sub(resolve, text)


class DriftFetchSteps(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.steps = load_steps()
        cls.jq = shutil.which("jq")
        if cls.jq is None:
            raise SystemExit("jq is required by the steps under test")

    def run_step(self, step_id, mode):
        step = self.steps[step_id]
        shell = SHELLS.get(step.get("shell"))
        self.assertIsNotNone(shell, f"{step_id}: shell {step.get('shell')!r} is not modelled")
        with tempfile.TemporaryDirectory(prefix="drift-step-") as td:
            scratch = Path(td)
            bindir = scratch / "bin"
            bindir.mkdir()
            for tool in ("curl", "gh", "npm"):
                fake = bindir / tool
                fake.write_text(FAKE.format(python=sys.executable, jq=self.jq, tag=UPSTREAM_TAG, sha=UPSTREAM_SHA))
                fake.chmod(0o755)
            home = scratch / "home"
            home.mkdir()
            output = scratch / "github_output"
            output.write_text("")
            log = scratch / "calls.ndjson"
            log.write_text("")
            script = scratch / "step.sh"
            script.write_text(substitute(step["run"], allow_token=False))
            env = {
                "PATH": f"{bindir}{os.pathsep}{os.environ.get('PATH', '')}",
                "HOME": str(home),
                "LANG": "C.UTF-8",
                "GITHUB_OUTPUT": str(output),
                "FAKE_LOG": str(log),
                "FAKE_MODE": mode,
            }
            for name, value in (step.get("env") or {}).items():
                env[name] = substitute(str(value), allow_token=True)
            done = subprocess.run([*shell, str(script)], cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            outputs = {}
            for line in output.read_text().splitlines():
                key, _, value = line.partition("=")
                outputs[key] = value
            calls = [json.loads(line) for line in log.read_text().splitlines() if line]
        return done.returncode, done.stdout, outputs, calls

    def run_summary(self, step_outputs):
        """Run the report step with the given upstream step outputs; GitHub gives "" for a missing one."""
        step = self.steps[SUMMARY_STEP]
        shell = SHELLS.get(step.get("shell"))
        self.assertIsNotNone(shell, f"{SUMMARY_STEP}: shell {step.get('shell')!r} is not modelled")

        def resolve(match):
            output = re.fullmatch(r"steps\.(\w+)\.outputs\.(\w+)", match.group(1))
            if output is None:
                raise AssertionError(f"expression the harness does not model: {match.group(1)!r}")
            return step_outputs.get(output.group(1), {}).get(output.group(2), "")

        with tempfile.TemporaryDirectory(prefix="drift-summary-") as td:
            scratch = Path(td)
            summary = scratch / "step_summary"
            summary.write_text("")
            output = scratch / "github_output"
            output.write_text("")
            script = scratch / "step.sh"
            script.write_text(step["run"])
            env = {
                "PATH": os.environ.get("PATH", ""),
                "HOME": str(scratch),
                "LANG": "C.UTF-8",
                "GITHUB_OUTPUT": str(output),
                "GITHUB_STEP_SUMMARY": str(summary),
            }
            for name, value in (step.get("env") or {}).items():
                env[name] = EXPRESSION.sub(resolve, str(value))
            done = subprocess.run([*shell, str(script)], cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
            written = dict(line.partition("=")[::2] for line in output.read_text().splitlines())
            return done.returncode, done.stdout, summary.read_text(), written

    def test_report_names_the_latest_semconv_release(self):
        code, log, summary, written = self.run_summary(HEALTHY_OUTPUTS)
        self.assertEqual(code, 0, log)
        # Positive control: a healthy run reports no operational failure, so the red case below
        # is the release lookup and not a report that always fails.
        self.assertEqual(written.get("had_op_failure"), "false", summary)
        self.assertIn(SEMCONV_RELEASE_TAG, summary, "the report does not name the latest semconv release")

        failed = {**HEALTHY_OUTPUTS, "semconv_release": {"ok": "false", "tag": ""}}
        code, log, summary, written = self.run_summary(failed)
        self.assertEqual(code, 0, log)
        self.assertEqual(written.get("had_op_failure"), "true",
                         f"a failed semconv release lookup was not counted as an operational failure\n{summary}")
        self.assertNotIn(SEMCONV_RELEASE_TAG, summary)

    def test_harness_positive_control(self):
        # Proves the harness executes each step to completion, so the red cases below are about
        # the property under test and not about a step that never ran.
        code, log, outputs, calls = self.run_step("proto_pin", "ok")
        self.assertEqual(code, 0, log)
        self.assertEqual(outputs.get("ok"), "true", log)
        self.assertEqual(outputs.get("drift"), "true", "synthetic bytes must differ from the vendored proto")
        self.assertTrue(calls, "the step made no upstream fetch")
        code, log, outputs, _ = self.run_step("latest", "ok")
        self.assertEqual((code, outputs.get("ok"), outputs.get("sdk")), (0, "true", "1.2.3"), log)

    def test_api_lookups_present_the_job_token(self):
        for step_id, (key, value) in API_STEPS.items():
            with self.subTest(step=step_id):
                code, log, outputs, calls = self.run_step(step_id, "ok")
                self.assertEqual(code, 0, log)
                api_calls = [call for call in calls
                             if call["tool"] == "gh"
                             or any(arg.startswith("https://api.github.com/") for arg in call["argv"])]
                self.assertTrue(api_calls, f"{step_id}: made no GitHub API call\n{log}")
                for call in api_calls:
                    if call["tool"] == "gh":
                        presented = call["gh_token"] == TOKEN
                    else:
                        presented = any(TOKEN in arg and "Authorization" in arg for arg in call["argv"])
                    self.assertTrue(presented, f"{step_id}: a GitHub API call did not present the job "
                                               f"token, so it shares the per-IP unauthenticated rate "
                                               f"limit: {call['tool']} {call['argv']}")
                self.assertEqual(outputs.get("ok"), "true", log)
                self.assertEqual(outputs.get(key), value, f"{step_id}: did not record the upstream {key}")

    def test_failed_fetch_is_reported_with_its_reason(self):
        for step_id in FETCH_STEPS:
            with self.subTest(step=step_id):
                code, log, outputs, calls = self.run_step(step_id, "fail")
                self.assertTrue(calls, f"{step_id}: made no fetch, so its failure path was not exercised")
                self.assertEqual(code, 0, f"{step_id}: a failed fetch must leave the step green; the "
                                          f"report step owns the operational failure\n{log}")
                self.assertEqual(outputs.get("ok"), "false", f"{step_id}: a failed fetch did not write ok=false")
                for index, call in enumerate(calls):
                    self.assertIn(f"synthetic-reason-{call['tool']}-{index}", log,
                                  f"{step_id}: fetch #{index} ({call['tool']}) failed but its reason was "
                                  f"discarded from the log\n{log}")


if __name__ == "__main__":
    unittest.main()
