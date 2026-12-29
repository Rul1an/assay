// The public replay has four decisions. The SDK pin canary makes an extra
// pre-discovery call, so its five-row log cannot stand in for the walkthrough.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

function checkGuide(docs) {
  const quick = fs.readFileSync(path.join(docs, 'getting-started/quickstart.md'), 'utf8');
  const guide = fs.readFileSync(path.join(docs, 'guides/verify-mcp-decisions-offline.md'), 'utf8');
  assert.ok(quick.includes('](../guides/verify-mcp-decisions-offline.md)'), 'missing offline handoff from Quick Start');
  assert.ok(guide.includes('(cd "$receiver" && assay evidence verify-incident-package incident.tar --format human)'),
    'missing human verification in the receiver directory');
}

export function filesystemProof(docs, bin, dir, command) {
  const assay = bin.path;
  checkGuide(docs);
  const options = { cwd: dir, encoding: 'utf8', timeout: 45000 };
  fs.writeFileSync(path.join(dir, 'files-mcp.json'), JSON.stringify({ mcpServers: { files: command } }));
  execFileSync('python3', [path.join(docs, 'guides/filesystem-replay.py')], options);
  const log = path.join(dir, 'decisions.ndjson');
  const original = fs.readFileSync(log);
  const prepared = JSON.parse(execFileSync(assay, ['evidence', 'prepare-incident-package',
    '--decision-log', 'decisions.ndjson', '--out', 'incident.tar'], options));
  assert.deepEqual(fs.readFileSync(log), original);
  assert.equal(prepared.outcome, 'package_verified');

  const archive = fs.readFileSync(path.join(dir, 'incident.tar'));
  const digest = createHash('sha256').update(archive).digest('hex');
  assert.equal(prepared.artifact_sha256, digest);
  const receiver = path.join(dir, 'receiver');
  fs.mkdirSync(receiver);
  fs.writeFileSync(path.join(receiver, 'incident.tar'), archive);
  const verify = (file, expectedExit, ...flags) => {
    const result = spawnSync(assay, ['evidence', 'verify-incident-package', file, ...flags],
      { ...options, cwd: receiver });
    assert.equal(result.status, expectedExit, result.error?.message || result.stderr);
    return result.stdout;
  };
  const json = verify('incident.tar', 0);
  assert.equal(json, verify('incident.tar', 0, '--format', 'json'));
  const report = JSON.parse(json);
  assert.equal(report.outcome, 'package_verified');
  assert.equal(report.artifact_sha256, digest);
  assert.equal(report.counts.examined, 4);

  fs.writeFileSync(path.join(receiver, 'incomplete.tar'), archive.subarray(0, 512));
  const refused = JSON.parse(verify('incomplete.tar', 2));
  assert.equal(refused.outcome, 'package_refused');
  assert.equal(refused.reason, 'input_shape');
  // The pinned 9.3.0 release has only JSON. The checkout must also explain the same bytes.
  if (bin.label === 'head') {
    const human = verify('incident.tar', 0, '--format', 'human');
    assert.ok(human.includes(`SHA-256: ${digest}`));
    const rows = human.split('\n').filter(line => line.includes(' | ') && !line.startsWith('Tool | '));
    const list = id => `list_directory | allow_with_obligations | allow | tools.allow | E_TOOL_UNCONSTRAINED | req_${id}`;
    assert.deepEqual(rows.sort(), [list(3), list(5), list(6),
      'write_file | deny | deny | unknown | P_TOOL_NOT_ALLOWED | req_4'].sort());
    assert.equal(verify('incomplete.tar', 2, '--format', 'human').trim(), 'Package refused (input_shape)');
  }
  assert.deepEqual(fs.readFileSync(path.join(receiver, 'incident.tar')), archive);
  console.log(`Filesystem replay: four verified decisions, truncated package refused (${bin.label})`);
}
