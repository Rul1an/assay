// The same two calls to the stand-in remote server, first straight through the relay and then with
// Assay in front of it. Needs `assay` on PATH. No account, key or network.
// Usage: node demo.mjs [new file that keeps the decision log]
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

const here = import.meta.dirname;
const env = { PATH: process.env.PATH, REMOTE_MCP_TOKEN: randomBytes(24).toString('hex') };

async function run(title, wrap) {
  const server = spawn(process.execPath, [path.join(here, 'server.mjs')], { env, stdio: ['ignore', 'pipe', 'inherit'] });
  const ran = [];
  const address = await new Promise((resolve) => {
    readline.createInterface({ input: server.stdout }).on('line', (line) => {
      const event = JSON.parse(line);
      if (event.address) resolve(event.address);
      if (event.ran) ran.push(event.ran);
    });
  });
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'assay-remote-'));
  const log = path.join(dir, 'decisions.ndjson');
  const relay = [process.execPath, path.join(here, 'relay.mjs'), address];
  const [command, ...args] = wrap ? ['assay', 'mcp', 'wrap', '--policy', path.join(here, 'policy.yaml'), '--label', 'notes',
    '--event-source', address, '--decision-log', log, '--', ...relay] : relay;
  const client = new Client({ name: 'demo', version: '1.0.0' });
  try {
    await client.connect(new StdioClientTransport({ command, args, env, stderr: 'ignore' }));
    console.log(`== ${title}`);
    for (const [name, input] of [['list_notes', {}], ['delete_note', { title: 'groceries' }]]) {
      const result = await client.callTool({ name, arguments: input });
      console.log(`${name}: ${result.isError ? 'refused' : result.content[0].text}`);
    }
    await client.close();
    console.log(`the remote server ran: ${ran.join(', ')}`);
    if (wrap) {
      const rows = fs.readFileSync(log, 'utf8').trim().split('\n').map((line) => JSON.parse(line).data);
      console.log(`the decision log says: ${rows.map((row) => `${row.tool} ${row.decision}`).join(', ')}`);
      if (process.argv[2]) fs.copyFileSync(log, process.argv[2], fs.constants.COPYFILE_EXCL);
    }
  } finally {
    server.kill();
    fs.rmSync(dir, { recursive: true });
  }
}

await run('without Assay', false);
console.log();
await run('with Assay', true);
