#!/usr/bin/env python3
"""Create a preflighted release; never modify an existing release or draft."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def publish():
    version = os.environ['VERSION']
    repository = os.environ['GITHUB_REPOSITORY']
    sha = os.environ['GITHUB_SHA']
    if not re.fullmatch(r'v\d+\.\d+\.\d+(?:[-.+][0-9A-Za-z.-]+)?', version):
        raise ValueError('VERSION must be a v-prefixed semver tag')
    if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repository):
        raise ValueError('invalid GITHUB_REPOSITORY')
    if not re.fullmatch(r'[0-9a-f]{40}', sha):
        raise ValueError('GITHUB_SHA must name the release commit')
    assets = sorted(Path('release').iterdir())
    if not assets or any(not p.is_file() or p.is_symlink() for p in assets):
        raise ValueError('release/ must contain preflighted regular asset files')
    if not Path('release_notes.md').is_file():
        raise ValueError('release_notes.md is missing')

    # A tag lookup misses drafts. A successful, fully paginated listing from
    # this contents:write job covers both drafts and published releases. Never
    # consume partial stdout from a failed page or infer absence from an error.
    response = subprocess.run(
        ['gh', 'api', '--paginate', '--slurp',
         f'repos/{repository}/releases?per_page=100'],
        capture_output=True, text=True, timeout=60, check=True,
    )
    pages = json.loads(response.stdout)
    if not isinstance(pages, list) or not pages:
        raise ValueError('release lookup returned invalid pages')
    for page in pages:
        if not isinstance(page, list):
            raise ValueError('release lookup returned an invalid page')
        for release in page:
            if (not isinstance(release, dict)
                    or not isinstance(release.get('tag_name'), str)
                    or type(release.get('draft')) is not bool):
                raise ValueError('release lookup returned invalid tag/draft metadata')
            if release['tag_name'] != version:
                continue
            if release['draft']:
                raise ValueError(
                    'existing draft preserved; inspect its assets and recover explicitly '
                    'as documented in docs/reference/release.md'
                )
            raise ValueError(
                'release already published; existing bytes preserved. '
                'See docs/reference/release.md for downstream retry and lost-response recovery'
            )

    # gh creates a draft, uploads, then publishes. If another run creates this
    # tag concurrently, create fails; there is deliberately no upload fallback.
    command = ['gh', 'release', 'create', version, *map(str, assets),
               '--repo', repository, '--verify-tag', '--target', sha,
               '--title', f'Assay {version}', '--notes-file', 'release_notes.md']
    if '-rc' in version or '-beta' in version:
        command.append('--prerelease')
    subprocess.run(command, check=True)


if __name__ == '__main__':
    try:
        publish()
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'::error::{error}', file=sys.stderr)
        sys.exit(1)
