// MCP client canary for `assay-mcp-server` in server mode.
//
// Drives the server built from this checkout with the official TypeScript client in three
// negotiation modes: `legacy` (the 2025 handshake), `auto` (2026-07-28 when the server offers
// it) and a 2026-07-28 pin, which has no fallback. Each session lists the tools and calls two of
// them against the repository's fixture policies. Server frames are recorded as received, so the
// 2026-07-28 result members the client does not model (the cache policy and the server identity
// under `_meta`) are checked on the wire. This is an Assay compatibility check with pinned
// packages, not an MCP conformance claim.
//
// Usage: node scripts/ci/mcp-client-canary/server-canary.mjs
// The server has one fixed place, the checkout's debug build (target/debug/assay-mcp-server); no
// executable path comes from the command line.
// Exit: 0 every expectation held, 1 an expectation failed, 2 the harness could not run a case.
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, '../../..');
const SERVER = path.join(ROOT, 'target/debug/assay-mcp-server');
const POLICY_ROOT = path.join(ROOT, 'tests/fixtures/mcp');
const MODERN = '2026-07-28';
const SERVER_INFO_KEY = 'io.modelcontextprotocol/serverInfo';
const RELEASE_TOOLS = [
  'assay_check_args',
  'assay_check_sequence',
  'assay_policy_decide',
  'assay_check_coverage',
  'assay_explain_trace',
  'assay_server_identity',
];
const MODES = [
  { label: 'legacy', option: 'legacy', era: 'legacy', revision: /^2025-\d\d-\d\d$/ },
  { label: 'auto', option: 'auto', era: 'modern', revision: new RegExp(`^${MODERN}$`) },
  { label: `pin ${MODERN}`, option: { pin: MODERN }, era: 'modern', revision: new RegExp(`^${MODERN}$`) },
];

class HarnessError extends Error {}

function serverIdentity() {
  // `assay-mcp-server --version` prints the name and version the server reports on the wire.
  const printed = execFileSync(SERVER, ['--version'], { encoding: 'utf8' }).trim();
  const match = /^assay-mcp-server (\S+)$/.exec(printed);
  if (!match) throw new HarnessError(`unexpected --version output: ${printed}`);
  return { name: 'assay-mcp-server', version: match[1] };
}

async function session(mode) {
  const transport = new StdioClientTransport({
    command: SERVER,
    args: ['--policy-root', POLICY_ROOT],
    stderr: 'pipe',
  });
  const stderr = [];
  transport.stderr?.on('data', (chunk) => stderr.push(chunk));
  const frames = [];
  let receive;
  Object.defineProperty(transport, 'onmessage', {
    configurable: true,
    get() { return receive && ((message, extra) => { frames.push(message); return receive(message, extra); }); },
    set(handler) { receive = handler; },
  });
  const client = new Client({ name: 'assay-mcp-server-canary', version: '0.0.0' }, {
    capabilities: {},
    versionNegotiation: { mode: mode.option, probe: { timeoutMs: 15000 } },
  });
  try {
    await client.connect(transport, { timeout: 30000 });
  } catch (error) {
    // A server that cannot be connected to in a mode is the regression this canary exists to
    // catch, so it is a failed expectation, not a harness fault.
    return { connectError: `${error?.message ?? error}; server stderr: ${Buffer.concat(stderr).toString().slice(-400)}` };
  }
  return { client, frames };
}

function expect(failures, label, condition, detail) {
  if (!condition) failures.push(`${label}: ${detail}`);
}

function payload(result) {
  const text = (result.content ?? []).map((c) => c.text ?? '').join('');
  try {
    return JSON.parse(text);
  } catch {
    return { unparsed: text };
  }
}

async function runMode(mode, identity, failures) {
  const label = mode.label;
  const { client, frames, connectError } = await session(mode);
  if (connectError) {
    failures.push(`${label}: connect failed: ${connectError}`);
    return { label, era: 'none', revision: 'none', tools: 0, frames: 0 };
  }
  try {
    const era = client.getProtocolEra();
    const revision = client.getNegotiatedProtocolVersion();
    expect(failures, label, era === mode.era, `negotiated era ${era}, expected ${mode.era}`);
    expect(failures, label, mode.revision.test(String(revision)), `negotiated revision ${revision}`);

    const listed = await client.listTools();
    const names = listed.tools.map((tool) => tool.name);
    expect(failures, label, JSON.stringify(names) === JSON.stringify(RELEASE_TOOLS), `tools ${JSON.stringify(names)}`);

    const check = await client.callTool({
      name: 'assay_check_args',
      arguments: { tool: 'discount_tool', arguments: { percent: 10 }, policy: 'policy.yaml' },
    });
    expect(failures, label, check.isError !== true, `assay_check_args returned an error: ${JSON.stringify(check)}`);
    expect(failures, label, payload(check).allowed === true, `assay_check_args did not allow: ${JSON.stringify(payload(check))}`);

    const who = await client.callTool({ name: 'assay_server_identity', arguments: {} });
    expect(failures, label, JSON.stringify(payload(who)) === JSON.stringify(identity), `identity ${JSON.stringify(payload(who))}`);

    // The wire, as received: every 2026-07-28 result names the server under `_meta`, the list
    // carries the recorded cache policy, and a 2025 session carries none of it.
    const results = frames.filter((frame) => frame && typeof frame === 'object' && 'result' in frame).map((frame) => frame.result);
    const lists = results.filter((result) => Array.isArray(result?.tools));
    expect(failures, label, lists.length === 1, `expected one tools/list result on the wire, saw ${lists.length}`);
    if (mode.era === 'modern') {
      for (const result of results) {
        expect(failures, label, JSON.stringify(result?._meta?.[SERVER_INFO_KEY]) === JSON.stringify(identity), `result without the server identity under _meta: ${JSON.stringify(result).slice(0, 200)}`);
        expect(failures, label, result?.resultType === 'complete', `result without resultType complete: ${JSON.stringify(result).slice(0, 200)}`);
      }
      for (const list of lists) {
        expect(failures, label, list.ttlMs === 0 && list.cacheScope === 'private', `tools/list cache policy ttlMs=${list.ttlMs} cacheScope=${list.cacheScope}`);
      }
    } else {
      for (const result of results) {
        expect(failures, label, result?._meta === undefined && result?.resultType === undefined, `2025 result carries 2026 members: ${JSON.stringify(result).slice(0, 200)}`);
      }
    }
    return { label, era, revision, tools: names.length, frames: frames.length };
  } finally {
    try { await client.close(); } catch { /* nothing to read after close */ }
  }
}

async function main() {
  const identity = serverIdentity();
  const failures = [];
  const summaries = [];
  for (const mode of MODES) {
    summaries.push(await runMode(mode, identity, failures));
  }
  for (const s of summaries) {
    console.log(`${s.label}: era=${s.era} revision=${s.revision} tools=${s.tools} frames=${s.frames}`);
  }
  if (failures.length) {
    for (const failure of failures) console.error(`FAIL ${failure}`);
    process.exit(1);
  }
  console.log(`assay-mcp-server canary: ${MODES.length} modes held against ${identity.name} ${identity.version}`);
}

main().catch((error) => {
  console.error(error instanceof HarnessError ? `harness: ${error.message}` : error?.stack ?? String(error));
  process.exit(2);
});
