import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const here = path.dirname(fileURLToPath(import.meta.url));
const example = path.resolve(here, '../../../docs/guides/print-tool-pin.mjs');
const identity = {
  server_id: 'test-server', tool_name: 'read_graph',
  schema_hash: 'a'.repeat(64), meta_hash: 'b'.repeat(64),
};
const tool = { name: 'read_graph', description: 'Read the graph', inputSchema: { type: 'object' }, tool_identity: identity };
// A protocol peer, not a replacement for SDK validation: the documented script uses the real
// pinned SDK over stdio. Record every request so a successful extraction cannot hide tool calls.
const peer = `
import fs from 'node:fs';
import readline from 'node:readline';
const pages = JSON.parse(fs.readFileSync('pages.json'));
fs.writeFileSync('peer.pid', String(process.pid));
for await (const line of readline.createInterface({input:process.stdin})) {
  const req = JSON.parse(line);
  fs.appendFileSync('requests.ndjson', line + '\\n');
  if (req.id === undefined) continue;
  let result;
  if (req.method === 'initialize') result = {protocolVersion:'2025-11-25',capabilities:{tools:{}},serverInfo:{name:'fixture',version:'1'}};
  else if (req.method === 'tools/list') {
    result = pages[req.params?.cursor ?? 'first'];
    if (result === 'hang') continue;
  }
  else throw new Error('unexpected request ' + req.method);
  console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result}));
}
`;

function run(pages, { existing = false, label = 'test-server', timeout = 15000 } = {}) {
  // Under the pinned dependency directory so the copy resolves exactly the canary's SDK.
  const dir = fs.mkdtempSync(path.join(here, '.pin-test-'));
  try {
    fs.copyFileSync(example, path.join(dir, 'print-tool-pin.mjs'));
    fs.writeFileSync(path.join(dir, 'peer.mjs'), peer);
    fs.writeFileSync(path.join(dir, 'pages.json'), JSON.stringify(pages));
    fs.writeFileSync(path.join(dir, 'mcp.json'), JSON.stringify({ mcpServers: {
      test: { command: process.execPath, args: [path.join(dir, 'peer.mjs')], cwd: dir },
    } }));
    if (existing) fs.writeFileSync(path.join(dir, 'observed.json'), 'keep these bytes');
    const proc = spawnSync(process.execPath, ['print-tool-pin.mjs', 'mcp.json', 'test', label, 'read_graph', 'observed.json'], {
      cwd: dir, encoding: 'utf8', timeout,
    });
    assert.equal(proc.error, undefined, String(proc.error));
    assert.equal(proc.signal, null, 'example must terminate without outer timeout');
    const requests = fs.existsSync(path.join(dir, 'requests.ndjson'))
      ? fs.readFileSync(path.join(dir, 'requests.ndjson'), 'utf8').trim().split('\n').map(JSON.parse) : [];
    assert(requests.every((r) => ['initialize', 'notifications/initialized', 'notifications/cancelled', 'tools/list'].includes(r.method)),
      `extracting a pin must not call tools: ${JSON.stringify(requests.map((r) => r.method))}`);
    const pidFile = path.join(dir, 'peer.pid');
    if (fs.existsSync(pidFile)) {
      assert.throws(() => process.kill(Number(fs.readFileSync(pidFile)), 0), { code: 'ESRCH' }, 'server must be stopped');
    }
    const output = path.join(dir, 'observed.json');
    return { ...proc, requests, saved: fs.existsSync(output) ? fs.readFileSync(output, 'utf8') : null };
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

test('prints the observed extension and retains definitions, without calling a tool', () => {
  const result = run({ first: { tools: [tool] } });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `tool_pins:\n  "read_graph":\n    server_id: "test-server"\n    tool_name: "read_graph"\n    schema_hash: "${'a'.repeat(64)}"\n    meta_hash: "${'b'.repeat(64)}"\n`);
  assert.deepEqual(JSON.parse(result.saved), [{ tools: [tool] }]);
});

test('prefers the namespaced identity over the legacy identity', () => {
  const preferred = { ...identity, schema_hash: 'c'.repeat(64) };
  const migrated = { ...tool, _meta: { 'dev.assay/tool_identity': preferred } };
  const result = run({ first: { tools: [migrated] } });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, new RegExp(preferred.schema_hash));
  assert.deepEqual(JSON.parse(result.saved), [{ tools: [migrated] }]);
});

test('does not fall back when a namespaced identity is present but invalid', () => {
  const migrated = { ...tool, _meta: { 'dev.assay/tool_identity': null } };
  const result = run({ first: { tools: [migrated] } });
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /tool_identity/);
  assert.equal(result.stdout, '');
  assert.equal(result.saved, null);
});

test('follows pagination before selecting a tool and retains all pages', () => {
  const pages = { first: { tools: [], nextCursor: 'page2', _meta: { note: 'retain' } }, page2: { tools: [tool] } };
  const result = run(pages);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(result.saved), [pages.first, pages.page2]);
  assert.deepEqual(result.requests.filter((r) => r.method === 'tools/list').map((r) => r.params?.cursor), [undefined, 'page2']);
});

for (const [name, pages, message] of [
  ['unwrapped server', { first: { tools: [{ name: 'read_graph', inputSchema: { type: 'object' } }] } }, /tool_identity/],
  ['missing tool', { first: { tools: [] } }, /exactly one/],
  ['duplicate target across pages', { first: { tools: [tool], nextCursor: 'page2' }, page2: { tools: [tool] } }, /exactly one/],
  ['empty cursor', { first: { tools: [tool], nextCursor: '' } }, /cursor/],
  ['repeated cursor', { first: { tools: [tool], nextCursor: 'again' }, again: { tools: [], nextCursor: 'again' } }, /cursor/],
  ['bad hash', { first: { tools: [{ ...tool, tool_identity: { ...identity, schema_hash: 'abc' } }] } }, /tool_identity/],
  ['wrong tool identity', { first: { tools: [{ ...tool, tool_identity: { ...identity, tool_name: 'other' } }] } }, /tool_identity/],
]) {
  test(`refuses ${name} without emitting a pin`, () => {
    const result = run(pages);
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, message);
    assert.equal(result.stdout, '');
    assert.equal(result.saved, null);
  });
}

test('refuses an identity from another wrap label', () => {
  const result = run({ first: { tools: [tool] } }, { label: 'other-label' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /tool_identity/);
  assert.equal(result.stdout, '');
});

test('does not overwrite existing observations', () => {
  const result = run({ first: { tools: [tool] } }, { existing: true });
  assert.equal(result.status, 1);
  assert.equal(result.stdout, '');
  assert.equal(result.saved, 'keep these bytes');
});

test('refuses an unfinished list after 64 pages', () => {
  const pages = { first: { tools: [tool], nextCursor: '1' } };
  for (let i = 1; i <= 64; i++) pages[String(i)] = { tools: [], nextCursor: String(i + 1) };
  const result = run(pages);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /64-page limit/);
  assert.equal(result.stdout, '');
  assert.equal(result.saved, null);
  assert.equal(result.requests.filter((r) => r.method === 'tools/list').length, 64);
});

test('a stalled listing reaches the deadline, emits no pin and stops the server', () => {
  const result = run({ first: 'hang' }, { timeout: 40000 });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /timed out|aborted|timeout/i);
  assert.equal(result.stdout, '');
  assert.equal(result.saved, null);
});
