// The canary's remote-server case: examples/remote-mcp-server, run as its README says.
//
// `assay mcp wrap` starts the example's relay, and the relay talks Streamable HTTP to the example's
// stand-in server, which needs a bearer token. The stand-in reports what it received and ran, so a
// refused call is checked on the server's side and not only in the client's answer. The same relay
// without Assay is the control: there the refused call does run.
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import readline from 'node:readline';

const ALLOWED = 'list_notes';
const DENIED = 'delete_note';
const NOTE = { title: 'groceries' };
// What a tools/call request looks like on the wire in each mode.
const WIRE = {
  legacy: { protocol: '2025-11-25', session: true },
  auto: { protocol: '2026-07-28', session: false },
};

// A copy next to the canary's pinned packages resolves exactly those. It is removed when the run ends.
export function stageExample(root, here) {
  const staged = fs.mkdtempSync(path.join(here, '.remote-example-'));
  process.once('exit', () => fs.rmSync(staged, { recursive: true, force: true }));
  fs.cpSync(path.join(root, 'examples/remote-mcp-server'), staged, { recursive: true });
  return staged;
}

async function startRemote(staged, token) {
  const child = spawn(process.execPath, [path.join(staged, 'server.mjs')],
    { env: { ...process.env, REMOTE_MCP_TOKEN: token }, stdio: ['ignore', 'pipe', 'inherit'] });
  const events = [];
  const url = await new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('exit', (code) => reject(new Error(`the stand-in server stopped with ${code}`)));
    readline.createInterface({ input: child.stdout }).on('line', (line) => {
      const event = JSON.parse(line);
      if (event.address) resolve(event.address);
      else events.push(event);
    });
  });
  const stop = () => new Promise((resolve) => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve();
    child.once('exit', resolve);
    child.kill('SIGKILL');
  });
  return { url, events, stop, ran: () => events.filter((e) => e.ran).map((e) => e.ran),
    calls: () => events.filter((e) => e.method === 'tools/call') };
}

async function startHttp(handler) {
  const server = http.createServer(handler);
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return { url: `http://127.0.0.1:${server.address().port}/mcp`,
    stop: () => { server.closeAllConnections(); server.close(); } };
}

const newToken = () => crypto.randomBytes(24).toString('hex');

export function remoteCases({ staged, failures, session, expect, negotiated, rowsAre, relayedIdentity, scratch }) {
  const relay = path.join(staged, 'relay.mjs');
  const policy = fs.readFileSync(path.join(staged, 'policy.yaml'), 'utf8');

  function through(remote, token, options) {
    return session({ label: 'notes', eventSource: remote.url, serverArgv: [relay, remote.url],
      env: token === undefined ? {} : { REMOTE_MCP_TOKEN: token }, ...options });
  }

  // Connecting must fail, and for the reason named: any other failure is not the one under test.
  async function refusesToConnect(label, remote, token, mode, reason) {
    const outcome = await through(remote, token, { direct: true, mode, dir: scratch('remote') })
      .then(async (s) => { await s.close(); return 'connected'; }, (error) => String(error.message));
    expect(failures, label, outcome.includes(reason), `expected a failure naming ${reason}, got ${outcome}`);
    expect(failures, label, token === undefined || !outcome.includes(token), 'the failure shows the token');
  }

  async function guarded(bin, mode) {
    const label = `${bin.label}: remote-server/${mode}`;
    const token = newToken();
    const remote = await startRemote(staged, token);
    try {
      const dir = scratch('remote');
      fs.writeFileSync(path.join(dir, 'policy.yaml'), policy);
      const out = (name) => path.join(dir, name);
      const s = await through(remote, token, { assay: bin.path, mode, dir, wrapArgs: [
        '--verbose', '--audit-log', out('audit.ndjson'), '--session-context-out', out('context.json'),
        '--session-stop-out', out('stop.json'), '--request-receipts-out', out('receipts.ndjson'),
        '--coverage-out', out('coverage.json'), '--state-window-out', out('state-window.json')] });
      negotiated(failures, label, s, mode);
      await s.listTools();
      const list = await s.call(ALLOWED);
      const denied = await s.call(DENIED, NOTE);
      const again = await s.call(ALLOWED);
      const rows = await s.close();
      expect(failures, label, !list.isError && list.text.includes(NOTE.title), `first list ${JSON.stringify(list)}`);
      expect(failures, label, denied.isError, `${DENIED} was not refused: ${JSON.stringify(denied)}`);
      expect(failures, label, !again.isError && again.text === list.text, `second list ${JSON.stringify(again)}`);
      rowsAre(failures, label, rows, [`${ALLOWED} allow E_TOOL_UNCONSTRAINED`, `${DENIED} deny P_TOOL_NOT_ALLOWED`,
        `${ALLOWED} allow E_TOOL_UNCONSTRAINED`]);
      expect(failures, label, rows.length > 0 && rows.every((r) => r.source === remote.url),
        `the decision rows name ${JSON.stringify(rows.map((r) => r.source))}, expected ${remote.url}`);
      expect(failures, label, remote.ran().join() === `${ALLOWED},${ALLOWED}`, `the remote server ran ${remote.ran()}`);
      const wire = remote.calls().map(({ tool, protocol, session: id }) => ({ tool, protocol, session: id }));
      const expected = [ALLOWED, ALLOWED].map((tool) => ({ tool, ...WIRE[mode] }));
      expect(failures, label, JSON.stringify(wire) === JSON.stringify(expected),
        `the remote server received ${JSON.stringify(wire)}, expected ${JSON.stringify(expected)}`);
      // Every file of the run, and everything Assay and the relay printed. The address is in the
      // decision log, so finding it there shows that this search reads what was written.
      const places = Object.fromEntries(fs.readdirSync(dir).map((name) => [name, fs.readFileSync(out(name), 'utf8')]));
      places['printed messages'] = s.stderr();
      places['answers to the client'] = JSON.stringify(s.frames);
      const holding = (text) => Object.keys(places).filter((name) => places[name].includes(text));
      expect(failures, label, Object.keys(places).length === 10 && holding(remote.url).includes('decisions.ndjson'),
        `the token search covers ${Object.keys(places)} and finds the address in ${holding(remote.url)}`);
      expect(failures, label, holding(token).length === 0, `the token is in ${holding(token)}`);
      const listed = s.frames.map((f) => f.result?.tools?.find((t) => t.name === ALLOWED)).find(Boolean);
      return relayedIdentity(listed);
    } finally { await remote.stop(); }
  }

  async function pinned(bin, mode, identity) {
    const label = `${bin.label}: remote-server/pins/${mode}`;
    const pin = (metaHash) => `${policy}tool_pins:\n  ${ALLOWED}:\n    server_id: notes\n    tool_name: ${ALLOWED}\n`
      + `    schema_hash: ${identity?.schema_hash}\n    meta_hash: ${metaHash}\n`;
    const token = newToken();
    for (const [metaHash, row, ran] of [
      [identity?.meta_hash, 'allow E_TOOL_UNCONSTRAINED', ALLOWED],
      ['0'.repeat(64), 'deny P_TOOL_DRIFT', ''],
    ]) {
      const remote = await startRemote(staged, token);
      try {
        const dir = scratch('remote');
        fs.writeFileSync(path.join(dir, 'policy.yaml'), pin(metaHash));
        const s = await through(remote, token, { assay: bin.path, mode, dir });
        await s.listTools();
        await s.call(ALLOWED);
        rowsAre(failures, label, await s.close(), [`${ALLOWED} ${row}`]);
        expect(failures, label, remote.ran().join() === ran, `the remote server ran ${remote.ran()}, expected ${ran}`);
      } finally { await remote.stop(); }
    }
  }

  // The remote server is gone: the client gets an answer, and the row still records only the decision.
  async function gone(bin, mode) {
    const label = `${bin.label}: remote-server/gone/${mode}`;
    const token = newToken();
    const remote = await startRemote(staged, token);
    try {
      const dir = scratch('remote');
      fs.writeFileSync(path.join(dir, 'policy.yaml'), policy);
      const s = await through(remote, token, { assay: bin.path, mode, dir });
      await s.listTools();
      await remote.stop();
      const list = await s.call(ALLOWED);
      rowsAre(failures, label, await s.close(), [`${ALLOWED} allow E_TOOL_UNCONSTRAINED`]);
      expect(failures, label, list.isError && list.text.includes('remote server: ECONN'), `got ${JSON.stringify(list)}`);
    } finally { await remote.stop(); }
  }

  const readme = fs.readFileSync(path.join(staged, 'README.md'), 'utf8');
  const documented = (pattern) => [...readme.matchAll(pattern)].map((m) => m[1].split(' '));

  // Makes and checks a package with the two commands the README shows. The checking happens in a
  // directory that holds nothing but the package, like at the person who receives it. With `refusal`
  // the log must yield no package, for that reason.
  function packaged(bin, label, log, { token, refusal } = {}) {
    const [prepare, verify, ...more] = documented(/^assay (evidence .*)$/gm);
    if (!verify || more.length) {
      failures.push(`${label}: the README must show one command that makes a package and one that checks it`);
      return;
    }
    const run = (args, cwd) => {
      const { status, stdout, stderr } = spawnSync(bin.path, args, { cwd, encoding: 'utf8', timeout: 20000 });
      let report = {};
      try { report = JSON.parse(stdout); } catch { /* reported below as a missing outcome */ }
      return { status, outcome: report.outcome, reason: report.reason, units: report.counts?.units,
        sha256: report.artifact_sha256, printed: stdout + stderr };
    };
    const sender = scratch('package');
    fs.writeFileSync(path.join(sender, 'decisions.ndjson'), log);
    const made = run(prepare, sender);
    const file = path.join(sender, 'incident.tar');
    if (refusal || !fs.existsSync(file)) {
      expect(failures, label, refusal && made.status === 2 && made.reason === refusal && !fs.existsSync(file),
        `expected ${refusal ?? 'a package in incident.tar'}, got ${JSON.stringify(made)}`);
      return;
    }
    const bytes = fs.readFileSync(file);
    const check = (content) => {
      const receiver = scratch('package');
      fs.writeFileSync(path.join(receiver, 'incident.tar'), content);
      return run(verify, receiver);
    };
    const checked = check(bytes);
    const units = log.trim().split('\n').length;
    const sha256 = crypto.createHash('sha256').update(bytes).digest('hex');
    for (const [who, got] of [['made', made], ['checked', checked]]) {
      expect(failures, label, got.status === 0 && got.outcome === 'package_verified' && got.units === units && got.sha256 === sha256,
        `${who}: expected a verified package ${sha256} with ${units} decisions, got ${JSON.stringify(got)}`);
      expect(failures, label, token === undefined || !got.printed.includes(token), `${who}: the report shows the token`);
    }
    const at = bytes.indexOf(log);
    expect(failures, label, at > 0, 'the package does not hold the decision log byte for byte');
    expect(failures, label, token === undefined || !bytes.includes(token), 'the package holds the token');
    const changed = Buffer.from(bytes);
    changed[Math.max(at, 0)] ^= 1;
    const refused = check(changed);
    expect(failures, label, refused.status === 2 && refused.outcome === 'package_refused',
      `a changed package must be refused, got ${JSON.stringify(refused)}`);
  }

  // What the README says about packages, for the decision log of each protocol version and for one
  // log that holds both sessions, as a client configured with a fixed log path leaves behind.
  async function packages(bin) {
    const label = `${bin.label}: remote-server/package`;
    const token = newToken();
    const remote = await startRemote(staged, token);
    const logs = {};
    try {
      for (const mode of Object.keys(WIRE)) {
        const dir = scratch('remote');
        fs.writeFileSync(path.join(dir, 'policy.yaml'), policy);
        const s = await through(remote, token, { assay: bin.path, mode, dir });
        negotiated(failures, `${label}/${mode}`, s, mode);
        await s.call(ALLOWED);
        await s.call(DENIED, NOTE);
        rowsAre(failures, `${label}/${mode}`, await s.close(),
          [`${ALLOWED} allow E_TOOL_UNCONSTRAINED`, `${DENIED} deny P_TOOL_NOT_ALLOWED`]);
        logs[mode] = fs.readFileSync(path.join(dir, 'decisions.ndjson'), 'utf8');
      }
    } finally { await remote.stop(); }
    for (const mode of Object.keys(WIRE)) packaged(bin, `${label}/${mode}`, logs[mode], { token });
    const both = logs.legacy + logs.auto;
    packaged(bin, `${label}/two sessions`, both, { token });
    // Two limits the README names. A package does not show that its log is the original one, and a
    // log can name only one address.
    const shortened = both.split('\n').filter((line) => !line.includes(DENIED)).join('\n');
    packaged(bin, `${label}/a log without its refused calls`, shortened, { token });
    const elsewhere = logs.auto.replaceAll(remote.url, `${remote.url}/other`);
    packaged(bin, `${label}/two addresses`, logs.legacy + elsewhere, { refusal: 'input_shape' });
  }

  // The README's demo prints what the README shows, with this binary first on PATH. With a file name
  // it also keeps its decision log, never over an existing file, and that log makes a package.
  function demo(bin) {
    const label = `${bin.label}: remote-server/demo`;
    const shown = [...readme.matchAll(/```text\n([\s\S]*?)```/g)].map((m) => m[1]);
    const [plain, keep, ...more] = documented(/^node (demo\.mjs.*)$/gm);
    if (!keep || more.length || shown.length !== 1) {
      failures.push(`${label}: the README must show the demo without and with a file name, and its output once`);
      return;
    }
    const dir = scratch('demo');
    const run = ([script, ...args]) => {
      const { status, stdout, stderr } = spawnSync(process.execPath, [path.join(staged, script), ...args], { cwd: dir, encoding: 'utf8', timeout: 60000,
        env: { ...process.env, PATH: `${path.dirname(bin.path)}${path.delimiter}${process.env.PATH}` } });
      return { status, stdout, stderr };
    };
    // The package command reads decisions.ndjson, so that is the file the demo has to leave.
    for (const [args, files] of [[plain, ''], [keep, 'decisions.ndjson']]) {
      const got = run(args);
      expect(failures, label, got.status === 0 && got.stdout === shown[0],
        `${args.join(' ')}: ${JSON.stringify(got)}, the README shows ${JSON.stringify(shown[0])}`);
      const left = fs.readdirSync(dir).join();
      expect(failures, label, left === files, `${args.join(' ')} must leave "${files}", it left "${left}"`);
    }
    const log = path.join(dir, 'decisions.ndjson');
    if (!fs.existsSync(log)) return; // reported just above
    const kept = fs.readFileSync(log, 'utf8');
    packaged(bin, `${label}/package`, kept);
    const again = run(keep);
    expect(failures, label, again.status !== 0 && again.stderr.includes('EEXIST') && fs.readFileSync(log, 'utf8') === kept,
      `the demo must not replace an existing file: ${JSON.stringify(again)}`);
  }

  // What the relay does on its own: the controls, and the failures that do not involve a policy.
  async function relayAlone(mode) {
    const label = `relay/${mode}`;
    const token = newToken();
    const remote = await startRemote(staged, token);
    try {
      const s = await through(remote, token, { direct: true, mode, dir: scratch('remote') });
      negotiated(failures, label, s, mode);
      const deleted = await s.call(DENIED, NOTE);
      await s.close();
      expect(failures, label, !deleted.isError && remote.ran().join() === DENIED,
        `without Assay ${DENIED} must run: ${JSON.stringify(deleted)}, ran ${remote.ran()}`);
      const received = remote.events.filter((e) => e.method).map((e) => e.method);
      expect(failures, label, received.at(-1) === (mode === 'legacy' ? 'DELETE' : 'tools/call'),
        `a 2025 session must be ended: the remote server received ${received}`);
      await refusesToConnect(`${label}/no token`, remote, undefined, mode, 'remote server: HTTP 401');
      await refusesToConnect(`${label}/wrong token`, remote, newToken(), mode, 'remote server: HTTP 401');
      expect(failures, label, remote.ran().length === 1, `a refused connection ran ${remote.ran().slice(1)}`);
    } finally { await remote.stop(); }

    const elsewhere = [];
    const other = await startHttp((request, response) => { elsewhere.push(request.headers); response.end(); });
    const redirecting = await startHttp((_, response) => response.writeHead(307, { location: other.url }).end());
    const silent = await startHttp((_, response) => response.writeHead(200, { 'content-type': 'text/event-stream' }).end());
    try {
      await refusesToConnect(`${label}/redirect`, redirecting, token, mode, 'remote server: HTTP 307');
      expect(failures, `${label}/redirect`, elsewhere.length === 0, `the other address received ${elsewhere.length} request(s)`);
      await refusesToConnect(`${label}/no answer`, silent, token, mode, 'remote server: closed the connection without an answer');
    } finally { for (const server of [other, redirecting, silent]) server.stop(); }
  }

  // What stdio gives for free and HTTP does not, shown with a slow server and spoken line by line:
  // - a request does not overtake the notification before it, and does not wait for ever for a server
  //   that never finishes its answer to that notification;
  // - client and server number their requests separately, so a failure to deliver the client's answer
  //   to the server's request 1 says nothing about the client's own request 1;
  // - a 2026-07-28 server only notices that a client gave up on a call when the request is closed.
  async function orderAndCancel() {
    let handling = false;
    let stuck = false;
    let refusedAnswer;
    const refused = new Promise((resolve) => { refusedAnswer = () => resolve('refused'); });
    let received;
    const arrived = new Promise((resolve) => { received = resolve; });
    const slow = await startHttp((request, response) => {
      let body = '';
      request.on('data', (chunk) => { body += chunk; }).on('end', () => {
        const { id, method } = JSON.parse(body);
        if (method === undefined) {
          response.writeHead(400).end();
          refusedAnswer();
          return;
        }
        if (id === undefined) {
          if (stuck) return;
          handling = true;
          setTimeout(() => { handling = false; response.writeHead(202).end(); }, 300);
          return;
        }
        response.writeHead(200, { 'content-type': 'text/event-stream' }).flushHeaders();
        received({ overtook: handling, closed: new Promise((resolve) => { response.once('close', () => resolve('closed')); }) });
      });
    });
    const child = spawn(process.execPath, [relay, slow.url], { stdio: ['pipe', 'pipe', 'ignore'] });
    let printed = '';
    child.stdout.on('data', (chunk) => { printed += chunk; });
    child.stdin.on('error', () => {}); // the relay has stopped, which the checks below report
    const say = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
    const stopped = new Promise((resolve) => { child.once('exit', () => resolve('stopped')); });
    const within = (promise, ms = 5000) => Promise.race([promise, stopped, new Promise((resolve) => { setTimeout(resolve, ms, 'still open'); })]);
    try {
      say({ method: 'notifications/roots/list_changed' });
      say({ id: 1, method: 'tools/call', params: { name: ALLOWED, arguments: {} } });
      const first = await within(arrived);
      expect(failures, 'relay/order', first.overtook === false, `the request must follow the notification: ${JSON.stringify(first)}`);
      say({ id: 1, result: {} });
      const answer = await within(refused);
      expect(failures, 'relay/numbering', answer === 'refused', `the client's answer to the remote server is ${answer}`);
      await new Promise((resolve) => { setTimeout(resolve, 200); });
      expect(failures, 'relay/numbering', printed === '', `an undelivered answer ended the client's own request: ${printed}`);
      say({ method: 'notifications/cancelled', params: { requestId: 1 } });
      const outcome = await within(first.closed);
      expect(failures, 'relay/cancelled', outcome === 'closed', `the request to the remote server is ${outcome}`);
      expect(failures, 'relay/cancelled', printed === '', `the client got an answer to a cancelled call: ${printed}`);
      stuck = true;
      const next = new Promise((resolve) => { received = () => resolve('arrived'); });
      say({ method: 'notifications/roots/list_changed' });
      say({ id: 2, method: 'tools/call', params: { name: ALLOWED, arguments: {} } });
      const second = await within(next, 15000);
      expect(failures, 'relay/order', second === 'arrived', `the request after an unanswered notification is ${second}`);
    } finally { child.kill(); slow.stop(); }
  }

  // Starts that would expose the token are refused before anything is sent, and without showing it.
  function refusals() {
    const token = newToken();
    for (const [name, args, value] of [
      ['a token among the arguments', ['https://mcp.example.com/mcp', token], undefined],
      ['a password in the address', [`https://notes:${token}@mcp.example.com/mcp`], undefined],
      ['an unencrypted address', ['http://mcp.example.com/mcp'], token],
      ['a token with a line break', ['https://mcp.example.com/mcp'], `${token}\n${token}`],
      ['an empty token', ['https://mcp.example.com/mcp'], ''],
    ]) {
      const env = { ...process.env };
      if (value !== undefined) env.REMOTE_MCP_TOKEN = value;
      const run = spawnSync(process.execPath, [relay, ...args], { env, input: '', encoding: 'utf8', timeout: 20000 });
      expect(failures, `relay/refuses ${name}`, run.status === 2 && run.stdout === '' && run.stderr.startsWith('relay: ') && !run.stderr.includes(token),
        `exit ${run.status}, printed ${JSON.stringify([run.stdout, run.stderr]).replaceAll(token, '<token>')}`);
    }
  }

  return { guarded, pinned, gone, packages, demo, relayAlone, orderAndCancel, refusals };
}
