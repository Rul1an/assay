// A stand-in for a remote MCP server: Streamable HTTP on this machine, behind a bearer token.
// It serves both protocol generations: 2025-11-25 with sessions, and 2026-07-28 without.
// Usage: REMOTE_MCP_TOKEN=... node server.mjs
// Prints its address, then one line for each request it receives and each tool it runs.
import { randomUUID } from 'node:crypto';
import http from 'node:http';
import { toNodeHandler } from '@modelcontextprotocol/node';
import { createMcpHandler, isLegacyRequest, McpServer, WebStandardStreamableHTTPServerTransport } from '@modelcontextprotocol/server';
import { z } from 'zod';

const token = process.env.REMOTE_MCP_TOKEN;
if (!token) {
  console.error('server: set REMOTE_MCP_TOKEN');
  process.exit(2);
}
const print = (event) => console.log(JSON.stringify(event));
const notes = new Set(['groceries', 'holiday']);

function create() {
  const server = new McpServer({ name: 'remote-notes', version: '1.0.0' });
  const tool = (name, description, inputSchema, run) => server.registerTool(name, { description, inputSchema }, async (input) => {
    print({ ran: name });
    return { content: [{ type: 'text', text: run(input) }] };
  });
  tool('list_notes', 'List the titles of all notes.', z.object({}), () => [...notes].join(', '));
  tool('delete_note', 'Delete a note.', z.object({ title: z.string() }), ({ title }) => (
    notes.delete(title) ? `deleted ${title}` : `no note called ${title}`));
  return server;
}

const modern = createMcpHandler(create, { legacy: 'reject' });
const sessions = new Map();

async function answer(request) {
  if (request.headers.get('authorization') !== `Bearer ${token}`) return new Response(null, { status: 401 });
  // The MCP method, or the HTTP one: GET opens the stream of a 2025 session and DELETE ends it.
  const { method, params } = request.method === 'POST' ? await request.clone().json() : request;
  print({ method, tool: params?.name, protocol: request.headers.get('mcp-protocol-version'),
    session: request.headers.has('mcp-session-id') });
  if (!(await isLegacyRequest(request))) return modern.fetch(request);
  let session = sessions.get(request.headers.get('mcp-session-id'));
  if (!session) {
    session = new WebStandardStreamableHTTPServerTransport({
      sessionIdGenerator: randomUUID,
      onsessioninitialized: (id) => { sessions.set(id, session); },
      onsessionclosed: (id) => { sessions.delete(id); },
    });
    await create().connect(session);
  }
  return session.handleRequest(request);
}

const listener = http.createServer(toNodeHandler({ fetch: answer }));
listener.listen(0, '127.0.0.1', () => print({ address: `http://127.0.0.1:${listener.address().port}/mcp` }));
