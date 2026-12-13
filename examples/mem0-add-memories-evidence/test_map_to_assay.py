"""Offline CLI contract tests using synthetic Mem0 results."""

import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE / "fixtures"
OBSERVED = "2026-04-13T12:00:00Z"
OSS = ("--from-oss", "--observed-at", OBSERVED)
ADD = {"id": "m1", "event": "ADD", "memory": "Blue"}


class MappingTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "sample.ndjson"
        self.wrapper = json.loads((FIXTURES / "valid.mem0.json").read_text())

    def invoke(self, source, *args, confirmed=True, minute=10):
        if not isinstance(source, Path):
            raw = source if isinstance(source, bytes) else json.dumps(source).encode()
            source = self.root / "input.json"
            source.write_bytes(raw)
        return subprocess.run(
            [
                sys.executable,
                HERE / "map_to_assay.py",
                source,
                "--output",
                self.out,
                "--import-time",
                f"2026-04-13T12:{minute}:00Z",
                *(["--confirm-synthetic"] if confirmed else []),
                *args,
            ],
            text=True,
            capture_output=True,
            check=False,
        )

    def mapped(self, source, *args, **kwargs):
        proc = self.invoke(source, *args, **kwargs)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return json.loads(self.out.read_bytes())

    def rejects(self, source, message, *args, **kwargs):
        proc = self.invoke(source, *args, **kwargs)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn(message, proc.stderr)
        self.assertNotIn("Traceback", proc.stderr)
        self.assertFalse(self.out.exists())

    def test_legacy_bytes_and_malformed(self):
        for name, minute in [("valid", 10), ("failure", 15)]:
            self.mapped(FIXTURES / f"{name}.mem0.json", minute=minute)
            self.assertEqual(self.out.read_bytes(), (FIXTURES / f"{name}.assay.ndjson").read_bytes())
            self.out.unlink()
        self.rejects(FIXTURES / "malformed.mem0.json", "event must be")

    def test_privacy_requires_explicit_confirmation(self):
        self.rejects(self.wrapper, "--confirm-synthetic", confirmed=False)
        self.rejects({"results": [ADD]}, "--confirm-synthetic", *OSS, confirmed=False)

    def test_oss_projection_and_source_identity(self):
        for extra in [{}, {"role": "user", "actor_id": None}, {"role": "user", "actor_id": "omit-me"}]:
            with self.subTest(extra=extra):
                raw = json.dumps({"results": [{**ADD, **extra}]}).encode()
                event = self.mapped(raw, *OSS)
                data = event["data"]
                self.assertEqual(
                    data["observed"]["results"], [{"id": "m1", "event": "ADD", "data": {"memory": "Blue"}}]
                )
                self.assertEqual(data["observed"]["timestamp"], OBSERVED)
                self.assertNotIn("observed_upstream_time", data)
                self.assertEqual(data["oss_source"]["sha256"], hashlib.sha256(raw).hexdigest())
                self.assertNotIn("omit-me", json.dumps(event))
                self.assertNotIn("actor_id", json.dumps(event))
                self.assertNotIn("role", json.dumps(event))
                self.out.unlink()
                other = self.mapped(raw + b"\n", *OSS)
                self.assertEqual(data["observed"], other["data"]["observed"])
                self.assertNotEqual(event["assaycontenthash"], other["assaycontenthash"])
                self.out.unlink()

    def test_subset_does_not_invent_missing_results_or_a_verdict(self):
        result = self.mapped({"results": [dict(ADD, id="m3"), ADD]}, *OSS)
        self.assertEqual([x["id"] for x in result["data"]["observed"]["results"]], ["m3", "m1"])
        self.assertNotIn("complete", result["data"])
        self.assertNotIn("verdict", result["data"])
        self.out.unlink()
        self.rejects({"results": []}, "non-empty", *OSS)

    def test_strict_source_shape_and_time(self):
        raw = {"results": [ADD]}
        self.rejects(raw, "missing required keys")
        self.rejects(raw, "--observed-at", "--from-oss")
        self.rejects(raw, "timezone", "--from-oss", "--observed-at", "2026-04-13")
        self.rejects(self.wrapper, "--from-oss", "--observed-at", OBSERVED)
        self.rejects(self.wrapper, "only results", *OSS)
        for field in [
            {"event": "UPDATE"},
            {"event": "DELETE"},
            {"metadata": {}},
            {"memory": "x" * 281},
            {"id": None},
            {"role": {}},
            {"actor_id": []},
        ]:
            with self.subTest(field=field):
                self.rejects({"results": [{**ADD, **field}]}, "results[0]", *OSS)

    def test_bounded_unique_results_both_modes(self):
        for source, args in [(self.wrapper, ()), ({"results": [ADD]}, OSS)]:
            item = source["results"][0]
            self.rejects(
                dict(source, results=[item, dict(item, id=" " + item["id"])]), "duplicate result", *args
            )
            rows = [dict(item, id=str(n)) for n in range(101)]
            self.rejects(dict(source, results=rows), "at most 100", *args)
            self.mapped(dict(source, results=rows[:100]), *args)
            self.out.unlink()

    def test_hostile_input(self):
        self.rejects(b" " * 262145, "262144")
        self.rejects(b"[" * 30 + b"]" * 30, "nesting")
        self.rejects(b'{"results":[],"results":[]}', "duplicate JSON key", *OSS)
        self.rejects({"results": [dict(ADD, memory="\ud800")]}, "Unicode", *OSS)
        self.mapped({"results": [dict(ADD, memory='["{}]' * 40)]}, *OSS)

    def test_confirmation_cannot_be_abbreviated(self):
        self.rejects(self.wrapper, "--confirm-synthetic", "--c", confirmed=False)

    def test_oss_reference_and_exact_input_limit(self):
        raw = json.dumps({"results": [ADD]}).encode().ljust(262144)
        data = self.mapped(raw, *OSS)["data"]
        self.assertEqual(data["oss_source"]["shape_reference"], "50d6f4435b39a94fcc410fc25b45e237849d3bc5")
        self.assertEqual(data["oss_source"]["timestamp_basis"], "caller_observation")

    def test_input_and_existing_output_survive_rejection(self):
        original = json.dumps(self.wrapper).encode()
        self.out.write_bytes(original)
        for source, args in [(self.out, ("--overwrite",)), ({"results": []}, (*OSS, "--overwrite"))]:
            proc = self.invoke(source, *args)
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(self.out.read_bytes(), original)

    def test_documented_oss_fixture(self):
        fixture = FIXTURES / "oss-add.json"
        data = self.mapped(fixture, *OSS)["data"]
        self.assertEqual(data["oss_source"]["sha256"], hashlib.sha256(fixture.read_bytes()).hexdigest())
        self.assertEqual(
            data["observed"]["results"], [{"id": "m1", "event": "ADD", "data": {"memory": "Blue"}}]
        )

    @unittest.skipIf(sys.platform == "win32", "POSIX surrogate escape")
    def test_invalid_run_id_preserves_existing_output(self):
        self.out.write_bytes(b"keep")
        proc = self.invoke(self.wrapper, "--assay-run-id", "bad\udcff", "--overwrite")
        self.assertNotEqual(proc.returncode, 0)
        self.assertEqual(self.out.read_bytes(), b"keep")
        self.assertNotIn("Traceback", proc.stderr)
