#!/usr/bin/env python3
"""Execute the release publication step with a synthetic gh, never live writes."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[2]

STUB = r'''#!PYTHON
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
with Path(os.environ['CALLS']).open('a') as stream:
    stream.write(json.dumps(args) + '\n')
state = os.environ['STATE']
if args[:2] == ['release', 'view'] or args[0] == 'api':
    listing = '--paginate' in args and '--slurp' in args
    hidden = state in ('draft-page2', 'published-page2', 'late-page-error')
    code = {'absent': 404, 'forbidden': 403, 'unavailable': 503, 'create-fails': 404}.get(state, 200)
    if listing and state in ('absent', 'create-fails'):
        print('[[]]'); sys.exit(0)
    if hidden and not listing:
        code = 404
    if state == 'late-page-error' and listing:
        print('[[{"tag_name":"v0.0.0","draft":false}]]'); sys.exit(1)
    if '--include' in args:
        print('HTTP/2.0 ' + str(code) + '\nContent-Type: application/json\n')
    if code != 200:
        print(json.dumps({'message': 'Not Found' if code == 404 else 'API failure'}))
        print('gh: API failure (HTTP ' + str(code) + ')', file=sys.stderr)
        sys.exit(1)
    record = {'id': 123, 'tag_name': os.environ['VERSION'],
              'draft': state not in ('published', 'published-page2'), 'assets': []}
    if state == 'partial':
        record['assets'] = [{'id': 99, 'name': 'payload.txt'}]
    if state == 'malformed':
        print('not json'); sys.exit(0)
    if state == 'wrong-type':
        record['draft'] = 'false'
    if state == 'missing-state':
        del record['draft']
    if state == 'wrong-tag':
        record['tag_name'] = 'v0.0.99'
    if listing:
        print(json.dumps([[{'tag_name': 'v0.0.0', 'draft': False}], [record]]))
    else:
        print(json.dumps(record))
    sys.exit(0)
if args[:2] in (['release', 'create'], ['release', 'upload'], ['release', 'edit']):
    if state == 'create-fails':
        sys.exit(1)
    sys.exit(0)
sys.exit(92)
'''


def publication_step(root=ROOT):
    workflow = yaml.safe_load((root / '.github/workflows/release.yml').read_text())
    steps = [s for s in workflow['jobs']['release']['steps']
             if s.get('name') == 'Create GitHub Release']
    if len(steps) != 1:
        raise AssertionError('expected one publication step')
    step = steps[0]
    if set(step) != {'name', 'env', 'shell', 'run'} or step['shell'] != 'bash':
        raise AssertionError('publication step must execute bash without skip/ignore overrides')
    if step['env'] != {'GH_TOKEN': '${{ secrets.GITHUB_TOKEN }}',
                       'VERSION': '${{ needs.release-contract.outputs.version }}'}:
        raise AssertionError('publication environment binding changed')
    return step['run']


class PublicationTest(unittest.TestCase):
    def run_case(self, state, version='v0.0.1', empty=False):
        with tempfile.TemporaryDirectory(prefix='assay-release-state-') as temporary:
            root = Path(temporary)
            (root / 'bin').mkdir()
            (root / 'release').mkdir()
            if not empty:
                (root / 'release/payload.txt').write_text('original payload\n')
            (root / 'release_notes.md').write_text('release notes\n')
            helper = ROOT / 'scripts/ci/publish-github-release.py'
            if helper.exists():
                (root / 'scripts/ci').mkdir(parents=True)
                shutil.copy2(helper, root / 'scripts/ci' / helper.name)
            gh = root / 'bin/gh'
            gh.write_text(STUB.replace('PYTHON', sys.executable, 1))
            gh.chmod(0o700)
            calls = root / 'calls.jsonl'
            # No auth or inherited GH_* state. Python selected by the workflow is this interpreter.
            (root / 'bin/python3').symlink_to(sys.executable)
            env = {'PATH': str(root / 'bin') + ':/usr/bin:/bin', 'HOME': temporary,
                   'VERSION': version, 'GITHUB_SHA': 'a' * 40,
                   'GITHUB_REPOSITORY': 'Rul1an/assay', 'STATE': state, 'CALLS': str(calls)}
            result = subprocess.run([shutil.which('bash'), '-e', '-o', 'pipefail', '-c',
                                     publication_step()], cwd=root, env=env,
                                    capture_output=True, text=True, timeout=15)
            commands = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
            writes = [c for c in commands if c[:2] in
                      (['release', 'create'], ['release', 'upload'], ['release', 'edit'])]
            return result, writes

    def test_absent_creates_release_with_assets(self):
        result, writes = self.run_case('absent')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([w[:2] for w in writes], [['release', 'create']])
        self.assertIn('release/payload.txt', writes[0])
        self.assertIn('--verify-tag', writes[0])
        self.assertEqual(writes[0][writes[0].index('--repo') + 1], 'Rul1an/assay')
        self.assertEqual(writes[0][writes[0].index('--target') + 1], 'a' * 40)

    def test_published_never_mutates_and_fails_visibly(self):
        result, writes = self.run_case('published')
        self.assertEqual(writes, [], 'must never replace published release bytes')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('published', result.stderr.lower())

    def test_lookup_errors_never_attempt_create(self):
        for state in ('forbidden', 'unavailable', 'malformed', 'missing-state', 'wrong-type'):
            with self.subTest(state=state):
                result, writes = self.run_case(state)
                self.assertEqual(writes, [], 'unknown state is not absence')
                self.assertNotEqual(result.returncode, 0)

    def test_existing_draft_is_preserved_for_explicit_recovery(self):
        for state in ('draft', 'partial'):
            with self.subTest(state=state):
                result, writes = self.run_case(state)
                self.assertEqual(writes, [], 'do not mix runs or race publication of an existing draft')
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('draft', result.stderr.lower())

    def test_prerelease_flag_is_preserved(self):
        for version, expected in [('v1.2.3', False), ('v1.2.3-rc1', True), ('v1.2.3-beta1', True)]:
            with self.subTest(version=version):
                result, writes = self.run_case('absent', version=version)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual('--prerelease' in writes[0], expected)

    def test_all_pages_and_drafts_are_checked_before_create(self):
        for state in ('draft-page2', 'published-page2', 'late-page-error'):
            with self.subTest(state=state):
                result, writes = self.run_case(state)
                self.assertEqual(writes, [], 'tag-only lookup or partial pagination must not authorize create')
                self.assertNotEqual(result.returncode, 0)

    def test_failed_create_does_not_fall_back_to_upload(self):
        result, writes = self.run_case('create-fails')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([w[:2] for w in writes], [['release', 'create']])

    def test_required_ci_executes_the_behavioral_suite(self):
        workflow = yaml.safe_load((ROOT / '.github/workflows/ci.yml').read_text())
        steps = workflow['jobs']['ci']['steps']
        selected = [s for s in steps if s.get('name') == 'Verify release publication state contract']
        self.assertEqual(selected, [{
            'name': 'Verify release publication state contract',
            'shell': 'bash', 'run': 'python3 scripts/ci/test_release_publication.py',
        }])
        install = next(i for i, s in enumerate(steps)
                       if s.get('name') == 'Editor-release hook pre-commit consumer')
        self.assertLess(install, steps.index(selected[0]))
        self.assertEqual(publication_step(), 'python3 scripts/ci/publish-github-release.py')
        release = yaml.safe_load((ROOT / '.github/workflows/release.yml').read_text())['jobs']['release']
        self.assertEqual(release['concurrency'], {
            'group': 'release-publication-${{ needs.release-contract.outputs.version }}',
            'cancel-in-progress': False,
        })
        self.assertEqual(release['permissions']['contents'], 'write')

    def test_empty_assets_fail_before_writes(self):
        result, writes = self.run_case('absent', empty=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(writes, [])


if __name__ == '__main__':
    unittest.main(verbosity=2)
