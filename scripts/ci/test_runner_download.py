#!/usr/bin/env python3
"""Exercise both real download blocks with synthetic archives; never provision a host.

The local entrypoint emits its actual guest payload into a fake Multipass pipe.
Only its download block and the cloud download block execute, in owned scratch.
User creation, package installation, credentials and services are not exercised.
"""

import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
VERSION = "0.0.42"


def archive(path, version=VERSION, extra="", listener_exit=0):
    with tarfile.open(path, "w:gz") as tar:
        for name, data in {
            "config.sh": "#!/bin/sh\nexit 0\n" + extra,
            "bin/Runner.Listener": f"#!/bin/sh\nprintf '%s\\n' '{version}'\nexit {listener_exit}\n",
        }.items():
            content = data.encode()
            member = tarfile.TarInfo(name)
            member.size = len(content)
            member.mode = 0o755
            tar.addfile(member, io.BytesIO(content))
    return hashlib.sha256(path.read_bytes()).hexdigest()


class RunnerDownload(unittest.TestCase):
    def exercise(self, route, arch="amd64", corruption=False, version=VERSION, curl_fail=False, listener_exit=0):
        with tempfile.TemporaryDirectory(prefix="runner-download-") as td:
            root = Path(td)
            scripts = root / "infra/bpf-runner"
            scripts.mkdir(parents=True)
            dest = root / "installed"
            dest.mkdir()
            fixture = root / "fixture.tar.gz"
            arm_fixture = root / "fixture-arm64.tar.gz"
            hashes = {"X64": archive(fixture, version, listener_exit=listener_exit),
                      "ARM64": archive(arm_fixture, version, "# arm64 fixture\n", listener_exit)}
            if corruption:
                archive(fixture, version, "# bytes not authorized by the checksum\n")
                archive(arm_fixture, version, "# arm64 bytes not authorized\n")
            # Synthetic pins are injected only into copies, never the source tree.
            for source in (ROOT / "infra/bpf-runner").glob("*.sh"):
                data = source.read_text()
                if source.name == "actions-runner.sh":
                    for variable, value in {
                        "ACTIONS_RUNNER_VERSION": VERSION,
                        "ACTIONS_RUNNER_SHA256_LINUX_X64": hashes["X64"],
                        "ACTIONS_RUNNER_SHA256_LINUX_ARM64": hashes["ARM64"],
                    }.items():
                        data, count = re.subn(rf'^{variable}="[^"\n]+"$',
                                              f'{variable}="{value}"', data, flags=re.MULTILINE)
                        self.assertEqual(count, 1, f"missing/duplicate fixture pin: {variable}")
                (scripts / source.name).write_text(data)
            env = dict(os.environ, TEST_ARCH=arch, TEST_FIXTURE=str(fixture),
                       TEST_ARM_FIXTURE=str(arm_fixture),
                       TEST_EVENTS=str(root / "events"), TEST_DEST=str(dest),
                       TEST_CURL_FAIL="1" if curl_fail else "0")
            # External commands are the boundary; checksum and extraction remain real.
            doubles = r'''
curl() {
    local output="" url="" arg
    while [ "$#" -gt 0 ]; do
        arg="$1"; shift
        case "$arg" in
            -o|--output) output="$1"; shift ;;
            https://*) url="$arg" ;;
        esac
    done
    printf '%s\n' "$url" >> "$TEST_EVENTS"
    if [[ "$url" == *releases/latest ]]; then
        printf '%s\n' '{"tag_name":"v0.0.42"}'
        return
    fi
    case "$url" in
        *linux-arm64-*) cp "$TEST_ARM_FIXTURE" "$output" ;;
        *) cp "$TEST_FIXTURE" "$output" ;;
    esac
    [ "$TEST_CURL_FAIL" = 0 ]
}
dpkg() { printf '%s\n' "$TEST_ARCH"; }
jq() { printf '%s\n' v0.0.42; }
chown() { :; }
'''
            if route == "local":
                fakebin = root / "bin"
                fakebin.mkdir()
                stub = fakebin / "multipass"
                stub.write_text('#!/bin/sh\ncat > "$TEST_PAYLOAD"\nexit 73\n')
                stub.chmod(0o755)
                env.update(PATH=str(fakebin) + os.pathsep + env["PATH"],
                           TEST_PAYLOAD=str(root / "guest.sh"))
                captured = subprocess.run(["bash", str(scripts / "register_local.sh"), "synthetic"],
                                          env=env, capture_output=True, text=True, timeout=10)
                self.assertEqual(captured.returncode, 73, captured.stderr)
                payload = (root / "guest.sh").read_text()
                preamble = payload.split("    # Ensure User", 1)[0]
                selection = payload.split("    # SOTA: Detect Architecture", 1)[1].split(
                    "    # Check for corruption", 1)[0]
                # Drop the comment's suffix, preserving the actual arch-selection code.
                selection = selection.split("\n", 1)[1]
                block = payload.split("    # Download Agent if missing or corrupt", 1)[1].split(
                    "    # ALWAYS Fix Permissions", 1)[0]
                script = doubles + preamble + selection + "\nCORRUPT=0\n" + block
                script = script.replace("/opt/actions-runner", str(dest))
            else:
                source = (scripts / "setup.sh").read_text()
                preamble = source.split("# 1. System Updates", 1)[0]
                block = source.split('if [ ! -f "$RUNNER_DIR/.runner" ]; then', 1)[1].split(
                    '\necho "✅ Setup Complete.', 1)[0]
                script = (doubles + preamble + '\nRUNNER_DIR="$TEST_DEST"\n'
                          'RUNNER_USER=synthetic REPO_URL=https://example.invalid/repo GITHUB_TOKEN=synthetic\n'
                          'if [ ! -f "$RUNNER_DIR/.runner" ]; then' + block)
            entry = scripts / "probe.sh"
            entry.write_text(script)
            result = subprocess.run(["bash", str(entry)], env=env, capture_output=True,
                                    text=True, timeout=10)
            events = (root / "events").read_text().splitlines() if (root / "events").exists() else []
            extracted = (dest / "config.sh").exists()
            return result, events, extracted

    @staticmethod
    def expected_url():
        return (f"https://github.com/actions/runner/releases/download/v{VERSION}/"
                f"actions-runner-linux-x64-{VERSION}.tar.gz")

    def test_version_whitespace_remains_accepted(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, extracted = self.exercise(route, version=VERSION + " \r")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(events, [self.expected_url()])
                self.assertTrue(extracted)

    def test_failed_listener_is_not_accepted_even_if_its_stdout_matches(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, _ = self.exercise(route, listener_exit=9)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("actions-runner-version-check-failed", result.stderr)
                self.assertEqual(events, [self.expected_url()])

    def test_version_and_checksums_have_one_source(self):
        for variable in ("ACTIONS_RUNNER_VERSION", "ACTIONS_RUNNER_SHA256_LINUX_ARM64",
                         "ACTIONS_RUNNER_SHA256_LINUX_X64"):
            with self.subTest(variable=variable):
                declarations = [path.name for path in (ROOT / "infra/bpf-runner").glob("*.sh")
                                if re.search(rf"^{variable}=", path.read_text(), re.MULTILINE)]
                self.assertEqual(declarations, ["actions-runner.sh"])

    def test_both_routes_use_the_shared_pin_for_each_supported_architecture(self):
        for route in ("local", "cloud"):
            for arch, package in (("amd64", "x64"), ("arm64", "arm64")):
                with self.subTest(route=route, arch=arch):
                    result, events, extracted = self.exercise(route, arch)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertTrue(extracted)
                    self.assertEqual(events, [
                        f"https://github.com/actions/runner/releases/download/v{VERSION}/"
                        f"actions-runner-linux-{package}-{VERSION}.tar.gz"])

    def test_wrong_archive_bytes_never_reach_extraction(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, extracted = self.exercise(route, corruption=True)
                self.assertEqual(events, [self.expected_url()])
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("actions-runner-checksum-mismatch", result.stderr)
                self.assertFalse(extracted)

    def test_download_failure_never_reaches_extraction(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, extracted = self.exercise(route, curl_fail=True)
                self.assertEqual(events, [self.expected_url()])
                self.assertIn("actions-runner-download-failed", result.stderr)
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse(extracted)

    def test_wrong_extracted_binary_version_is_rejected(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, _ = self.exercise(route, version="0.0.41")
                self.assertEqual(events, [self.expected_url()])
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("actions-runner-version-mismatch", result.stderr)

    def test_unsupported_architecture_is_rejected_before_download(self):
        for route in ("local", "cloud"):
            with self.subTest(route=route):
                result, events, extracted = self.exercise(route, arch="s390x")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("actions-runner-unsupported-architecture", result.stderr)
                self.assertEqual(events, [])
                self.assertFalse(extracted)


if __name__ == "__main__":
    unittest.main()
