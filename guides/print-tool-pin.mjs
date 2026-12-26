// Copy next to the dependencies in mcp-client-canary/package.json. See own-server-pins.md.
import fs from 'node:fs';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';
import { z } from 'zod';

async function main() {
  const [configFile, serverKey, label, toolName, output, ...extra] = process.argv.slice(2);
  if (!output || extra.length) throw new Error('Usage: node print-tool-pin.mjs CONFIG SERVER_KEY WRAP_LABEL TOOL_NAME NEW_OBSERVATIONS.json');
  const config = JSON.parse(fs.readFileSync(configFile, 'utf8')).mcpServers?.[serverKey];
  const server = z.object({
    command: z.string().min(1), args: z.array(z.string()).optional(),
    cwd: z.string().optional(), env: z.record(z.string(), z.string()).optional(),
  }).parse(config);
  // Catch existing files before starting a server; wx below also covers a concurrent creator.
  if (fs.existsSync(output)) throw new Error('Observation file already exists; choose a new path');
  const transport = new StdioClientTransport({ ...server, stderr: 'inherit' });
  const client = new Client({ name: 'assay-pin-example', version: '1' }, {
    capabilities: {}, versionNegotiation: { mode: 'legacy' },
  });
  const signal = AbortSignal.timeout(30000);
  const pages = [];
  try {
    await client.connect(transport, { signal, timeout: 30000 });
    // The public request overload preserves the full tool definition, including the
    // legacy field that listTools() strips during SDK validation.
    const pageSchema = z.looseObject({
      tools: z.array(z.looseObject({ name: z.string() })), nextCursor: z.string().optional(),
    });
    const seen = new Set();
    let cursor;
    for (;;) {
      if (pages.length === 64) throw new Error('Tool list exceeds this example\'s 64-page limit');
      const page = await client.request({ method: 'tools/list', ...(cursor === undefined ? {} : { params: { cursor } }) },
        pageSchema, { signal, timeout: 30000 });
      pages.push(page);
      if (page.nextCursor === undefined) break;
      if (!page.nextCursor || seen.has(page.nextCursor)) throw new Error('Empty or repeated tool-list cursor');
      cursor = page.nextCursor;
      seen.add(cursor);
    }
  } finally {
    await client.close();
  }
  const matches = pages.flatMap((page) => page.tools).filter((tool) => tool.name === toolName);
  if (matches.length !== 1) throw new Error('Expected exactly one matching tool in the complete list');
  const pinSchema = z.object({
    server_id: z.literal(label), tool_name: z.literal(toolName),
    schema_hash: z.string().regex(/^[0-9a-f]{64}$/), meta_hash: z.string().regex(/^[0-9a-f]{64}$/),
  });
  const tool = matches[0];
  const identityKey = 'dev.assay/tool_identity';
  const identity = tool._meta && Object.hasOwn(tool._meta, identityKey)
    ? tool._meta[identityKey]
    : tool.tool_identity;
  const pin = pinSchema.safeParse(identity);
  if (!pin.success) throw new Error('Missing or invalid tool_identity; use assay mcp wrap with the expected --label');
  // These are parsed response objects, not original wire bytes or authenticated evidence.
  fs.writeFileSync(output, JSON.stringify(pages, null, 2) + '\n', { flag: 'wx', mode: 0o600 });
  const fields = Object.entries(pin.data).map(([key, value]) => `    ${key}: ${JSON.stringify(value)}\n`).join('');
  process.stdout.write(`tool_pins:\n  ${JSON.stringify(toolName)}:\n${fields}`);
}

main().catch((error) => { console.error(error.message); process.exitCode = 1; });
