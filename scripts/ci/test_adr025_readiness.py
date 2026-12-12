"""Exercise both shell entry points, including the release-side recomputation."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import adr025_readiness as readiness

CI = Path(__file__).resolve().parent


class Readiness(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "meta").mkdir()
        self.path = self.root / "nightly_readiness.json"
        self.rows = [
            {
                "databaseId": i,
                "attempt": 1,
                "headSha": f"{i:040x}",
                "createdAt": f"2026-12-{i:02}T00:00:00Z",
                "job": "success",
                "conclusion": "success",
            }
            for i in range(20, 0, -1)
        ]

    def build(self, count=20, change=lambda report: None):
        (self.root / "meta/runs.json").write_text(json.dumps(self.rows))
        for row in self.rows[:count]:
            path = self.root / "reports" / str(row["databaseId"]) / "measurement.json"
            path.parent.mkdir(parents=True, exist_ok=True)
            data = {k: row[k] for k in ("databaseId", "attempt", "headSha")}
            data.update(scenario="verify-pair-v1", trials=[[0, 2, 15]] * 50)
            change(data)
            path.write_text(json.dumps(data))
        subprocess.run(
            ["bash", CI / "adr025-soak-readiness-report.sh", self.root, self.root],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        return json.loads(self.path.read_text())

    def gate(self, expected):
        p = subprocess.run(
            ["bash", CI / "adr025-soak-enforce.sh", "--readiness", self.path],
            check=False,
            capture_output=True,
            text=True,
            cwd=CI.parents[1],
        )
        self.assertEqual(p.returncode, expected, p.stdout + p.stderr)

    def test_workflow_uses_unfiltered_history(self):
        workflows = CI.parents[1] / ".github/workflows"
        nightly = (workflows / "adr025-nightly-evidence.yml").read_text()
        release = (
            (workflows / "release.yml")
            .read_text()
            .split("ADR-025 enforce readiness")[1]
            .split("ADR-025 closure")[0]
        )
        self.assertNotIn("--status success", nightly + release)
        self.assertIn("adr025_readiness.py measure", nightly)
        self.assertIn("adr025_readiness.py history", nightly)
        self.assertIn("ADR025_RUN_ID", release)

    def test_release_identity(self):
        self.build()
        for key in ("ADR025_RUN_ID", "ADR025_ATTEMPT", "ADR025_SHA"):
            with patch.dict(os.environ, {key: "wrong"}):
                self.gate(2)

    def test_collect_actual_job_and_attempt(self):
        self.rows[0]["attempt"] = 3

        def github(*args):
            if args[0:2] == ("run", "list"):
                self.assertNotIn("--status", args)
                return json.dumps(self.rows[:2])
            if args[0] == "api":
                failed = "/20/attempts/3/jobs" in args[1]
                return json.dumps(
                    [
                        {
                            "name": readiness.JOB,
                            "conclusion": "failure" if failed else "success",
                        }
                    ]
                )
            self.assertIn(
                "adr025-measurement-" + ("3" if args[2] == "20" else "1"), args
            )
            return ""

        with (
            patch.dict(os.environ, {"GITHUB_RUN_ID": "20"}),
            patch.object(readiness, "gh", github),
        ):
            readiness.history(self.root)
        rows = json.loads((self.root / "meta/runs.json").read_text())
        self.assertEqual([r["job"] for r in rows], ["failure", "success"])

    def test_reject_duplicate_and_unbound_rows(self):
        self.build()
        data = json.loads(self.path.read_text())
        data["runs"][1] = data["runs"][0]
        self.path.write_text(json.dumps(data))
        self.gate(2)

    def test_invalid_durations_and_codes(self):
        for trial in ([True, 2, 1], [0, 2, 0], [0, 2, 100000]):
            self.build(change=lambda d, t=trial: d["trials"].__setitem__(0, t))
            self.gate(2)

    def test_metadata_alone_is_not_evidence(self):
        self.build(0)
        self.gate(2)

    def test_happy_path_and_tamper(self):
        data = self.build()
        self.gate(0)
        self.assertEqual(data["window"]["trial_samples"], 1000)
        self.assertEqual(data["latency_ms"]["p95"], 15)
        data["window"]["reports_ingested"] = 0
        self.path.write_text(json.dumps(data))
        self.gate(2)

    def test_job_failure_despite_green_workflow(self):
        self.rows[0]["job"] = "failure"
        data = self.build()
        self.assertEqual(data["rates"]["infra_fail_rate"], 0.05)
        self.gate(1)

    def test_incomplete(self):
        self.build(13)
        self.gate(2)

    def test_failed_checks(self):
        self.build(change=lambda d: d["trials"].__setitem__(0, [0, 0, 5]))
        self.gate(1)

    def test_replayed_measurement(self):
        self.build(change=lambda d: d.update(attempt=2))
        self.gate(2)

    def test_one_missing_stays_in_denominator(self):
        data = self.build(19)
        self.assertEqual(data["rates"]["unknown_rate"], 0.05)
        self.assertEqual(data["rates"]["success_rate"], 0.95)
        self.gate(0)

    def test_current_missing(self):
        self.build(change=lambda d: d.clear() if d["databaseId"] == 20 else None)
        self.gate(2)

    def test_legacy_and_invalid(self):
        self.path.write_bytes((CI / "fixtures/adr025/readiness_pass.json").read_bytes())
        self.gate(2)
        self.path.write_text("{")
        self.gate(2)


if __name__ == "__main__":
    unittest.main()
