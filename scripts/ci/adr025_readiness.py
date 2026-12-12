"""ADR-025 measured window. The release recomputes the nightly projection."""

import json
import math
import os
import re
import subprocess
import sys
import time
from collections import Counter
from datetime import datetime
from pathlib import Path

POLICY = Path(__file__).resolve().parents[2] / "schemas/soak_readiness_policy_v1.json"
TRIALS = 50
EXPECTED_CODES = [0, 2]
SCENARIO = "verify-pair-v1"
JOB = "bundle verification soak (informational)"
WORKFLOW = "adr025-nightly-evidence.yml"
IDENTITY = ("databaseId", "attempt", "headSha")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unique(items):
    result = dict(items)
    require(len(items) == len(result), "duplicate JSON key")
    return result


def read(path, limit=65536):
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(len(raw) <= limit, "oversized input")
    return json.loads(raw, object_pairs_hook=unique)


def measure(binary, output):
    vectors = Path("conformance/privileged-mcp-action-v0/vectors")
    good = vectors / "ok-001-deny-bound-observation.bundle.tar.gz"
    bad = vectors / "bad-101-tampered-bundle.bundle.tar.gz"
    require(good.is_file() and bad.is_file(), "missing verification fixture")
    trials = []
    deadline = time.monotonic() + 60
    for _ in range(TRIALS):
        start = time.monotonic()
        codes = []
        for bundle in (good, bad):
            result = subprocess.run(
                [binary, "evidence", "verify", bundle],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                timeout=deadline - time.monotonic(),
                check=False,
            )
            if bundle == bad and result.returncode == EXPECTED_CODES[1]:
                require(
                    b"IntegrityEventHash" in result.stderr,
                    "unexpected rejection reason",
                )
            codes.append(result.returncode)
        trials.append([*codes, math.ceil((time.monotonic() - start) * 1000)])
    report = {
        "databaseId": int(os.environ["GITHUB_RUN_ID"]),
        "attempt": int(os.environ["GITHUB_RUN_ATTEMPT"]),
        "headSha": os.environ["GITHUB_SHA"],
        "scenario": SCENARIO,
        "trials": trials,
    }
    output.write_text(json.dumps(report))
    return int(any(t[:2] != EXPECTED_CODES for t in trials))


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True, timeout=30).strip()


def recent_runs(policy):
    limit = policy["window"]["runs_observed_target"]
    return json.loads(
        gh(
            "run",
            "list",
            "--workflow",
            WORKFLOW,
            "--branch",
            "main",
            "--limit",
            str(limit),
            "--json",
            "databaseId,attempt,headSha,createdAt",
        )
    )


def history(root):
    """Use actual job conclusions, including jobs in otherwise successful workflows."""
    current = int(os.environ["GITHUB_RUN_ID"])
    rows = recent_runs(read(POLICY))
    require(rows and rows[0]["databaseId"] == current, "not the latest main run")
    for row in rows:
        rid, attempt = row["databaseId"], row["attempt"]
        row["job"] = "unknown"
        try:
            jobs = json.loads(
                gh(
                    "api",
                    f"repos/{{owner}}/{{repo}}/actions/runs/{rid}/attempts/{attempt}/jobs",
                    "--jq",
                    ".jobs | map({name, conclusion})",
                )
            )
            matches = [j["conclusion"] for j in jobs if j["name"] == JOB]
            if len(matches) == 1:
                row["job"] = matches[0] or "unknown"
                gh(
                    "run",
                    "download",
                    str(rid),
                    "-n",
                    f"adr025-measurement-{attempt}",
                    "-D",
                    str(root / "reports" / str(rid)),
                )
        except subprocess.SubprocessError:
            print(f"Run {rid} has unavailable job or measurement data", file=sys.stderr)
            row["job"] = "unavailable" if row["job"] == "success" else row["job"]
    (root / "meta").mkdir(parents=True, exist_ok=True)
    (root / "meta/runs.json").write_text(json.dumps(rows))


def valid(report, row):
    if not isinstance(report, dict) or report.get("scenario") != SCENARIO:
        return False
    if any(
        type(report.get(k)) is not type(row[k]) or report[k] != row[k] for k in IDENTITY
    ):
        return False
    trials = report.get("trials")
    return (
        isinstance(trials, list)
        and len(trials) == TRIALS
        and all(
            isinstance(t, list)
            and len(t) == 3
            and all(type(x) is int for x in t)
            and 0 < t[2] <= 60000
            for t in trials
        )
    )


def project(rows, policy):
    require(
        isinstance(rows, list)
        and 0 < len(rows) <= policy["window"]["runs_observed_target"],
        "invalid window size",
    )
    seen = set()
    counts = Counter()
    durations = []
    previous = None
    for row in rows:
        rid = row["databaseId"]
        require(
            type(rid) is int and rid > 0 and rid not in seen, "invalid or repeated run"
        )
        seen.add(rid)
        require(
            type(row["attempt"]) is int
            and row["attempt"] > 0
            and re.fullmatch("[0-9a-f]{40}", row["headSha"]),
            "invalid run identity",
        )
        stamp = datetime.strptime(row["createdAt"], "%Y-%m-%dT%H:%M:%SZ")
        require(previous is None or stamp <= previous, "window not newest first")
        previous = stamp
        report = row["measurement"]
        job = row["job"]
        if report is None:
            outcome = (
                "infra_fail"
                if job in ("failure", "timed_out", "cancelled")
                else "unknown"
            )
        else:
            require(valid(report, row), "invalid or unrelated trial data")
            durations.extend(t[2] for t in report["trials"])
            if any(t[:2] != EXPECTED_CODES for t in report["trials"]):
                outcome = "contract_fail"
            elif job == "success":
                outcome = "success"
            else:
                outcome = "infra_fail"
        counts[outcome] += 1
    durations.sort()
    n = len(rows)
    return {
        "schema_version": "adr025-nightly-readiness-v1",
        "classifier_version": policy["classifier_version"],
        "runs": rows,
        "window": {
            "runs_observed": n,
            "reports_ingested": len(durations) // TRIALS,
            "trial_samples": len(durations),
            "window_start": rows[-1]["createdAt"],
            "window_end": rows[0]["createdAt"],
        },
        "rates": {
            k + "_rate": counts[k] / n
            for k in (
                "success",
                "contract_fail",
                "infra_fail",
                "unknown",
                "policy_fail",
            )
        },
        "latency_ms": {
            f"p{p}": durations[math.ceil(p * len(durations) / 100) - 1]
            if durations
            else None
            for p in (50, 95)
        },
    }


def build(root, out):
    policy = read(POLICY)
    rows = read(root / "meta/runs.json")
    require(
        isinstance(rows, list)
        and len(rows) <= policy["window"]["runs_observed_target"],
        "bad history",
    )
    for row in rows:
        rid = row["databaseId"]
        require(type(rid) is int, "invalid id")
        row["measurement"] = None
        try:
            data = read(root / "reports" / str(rid) / "measurement.json", 16384)
            if valid(data, row) and row["job"] != "unavailable":
                row["measurement"] = data
            else:
                print(f"Invalid measurement for {rid}", file=sys.stderr)
        except (OSError, ValueError, RecursionError):
            print(f"Missing or malformed measurement for {rid}", file=sys.stderr)
    report = project(rows, policy)
    out.mkdir(parents=True, exist_ok=True)
    (out / "nightly_readiness.json").write_text(json.dumps(report, allow_nan=False))
    summary = ["# ADR-025 bundle verification", ""]
    for key in ("window", "rates", "latency_ms"):
        summary.extend(f"- {k} = {v}" for k, v in report[key].items())
    (out / "nightly_readiness.md").write_text("\n".join(summary) + "\n")


def enforce(policy_path, path):
    policy, report = read(policy_path), read(path, 524288)
    rows = report["runs"]
    expected = project(rows, policy)
    require(
        json.dumps(report, sort_keys=True, allow_nan=False)
        == json.dumps(expected, sort_keys=True),
        "readiness differs from measured window",
    )
    latest = rows[0]
    for key, name in zip(IDENTITY, ("ADR025_RUN_ID", "ADR025_ATTEMPT", "ADR025_SHA")):
        if name in os.environ:
            require(str(latest[key]) == os.environ[name], "wrong latest run")
    if "ADR025_RUN_ID" in os.environ:
        # A partial list or an older successful window cannot stand in for the latest history.
        require(
            [{k: row[k] for k in (*IDENTITY, "createdAt")} for row in rows]
            == recent_runs(policy),
            "history differs from current main runs",
        )
    require(
        report["window"]["reports_ingested"]
        >= policy["window"]["runs_observed_minimum"],
        "insufficient valid measurements",
    )
    require(latest["measurement"] is not None, "latest measurement absent")
    rates = report["rates"]
    limits = policy["thresholds"]
    if rates["success_rate"] < limits["success_rate_min"] or any(
        rates[k + "_rate"] > limits[k + "_rate_max"]
        for k in ("infra_fail", "contract_fail", "unknown")
    ):
        print("Policy failed", rates)
        return 1
    print("Pass: measured window meets policy thresholds", report["window"])
    return 0


if __name__ == "__main__":
    try:
        command, *args = sys.argv[1:]
        operation = {
            "measure": measure,
            "history": history,
            "build": build,
            "enforce": enforce,
        }[command]
        sys.exit(operation(*map(Path, args)))
    except (
        OSError,
        KeyError,
        TypeError,
        ValueError,
        RecursionError,
        subprocess.SubprocessError,
    ) as exc:
        print(f"Measurement error: {exc}", file=sys.stderr)
        sys.exit(2)
