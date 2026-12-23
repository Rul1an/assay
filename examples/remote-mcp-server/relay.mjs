// Puts `assay mcp wrap` in front of a remote MCP server: stdio on Assay's side, Streamable HTTP on
// the other. It passes messages on as they are and makes no policy decision.
// Usage: node relay.mjs <address>
// If the server needs a bearer token, put it in REMOTE_MCP_TOKEN. The relay never prints it.
import { setTimeout as sleep } from 'node:timers/promises';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/client';
import { StdioServerTransport } from '@modelcontextprotocol/server/stdio';

function refuse(message) {
  console.error(`relay: ${message}`);
  process.exit(2);
}

const [address, ...extra] = process.argv.slice(2);
const token = process.env.REMOTE_MCP_TOKEN;
if (!URL.canParse(address) || extra.length) refuse('give one argument, the address of the server; a token goes in REMOTE_MCP_TOKEN');
const url = new URL(address);
const local = ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname);
if (url.protocol !== 'https:' && !(url.protocol === 'http:' && local)) refuse('use an https address; http only works for this machine');
// Node repeats an address with a password, and a header value it cannot send, in its error message.
// Both stop here.
if (url.username || url.password) refuse('take the name and password out of the address');
if (token !== undefined && !/^[\x21-\x7e]+$/.test(token)) refuse('REMOTE_MCP_TOKEN is empty or has a space, line break or other character a token cannot have');

// The SDK does not follow a redirect to another host or port, so the token stays with this server.
const remote = new StreamableHTTPClientTransport(url, { requestInit: token ? { headers: { Authorization: `Bearer ${token}` } } : {} });
const assay = new StdioServerTransport();
const reason = (error) => (error.status ? `HTTP ${error.status}` : error.cause?.code ?? error.message);

const unanswered = new Map(); // request id -> how to close that request
function fail(id, message) {
  if (unanswered.delete(id)) reply({ jsonrpc: '2.0', id, error: { code: -32603, message: `remote server: ${message}` } });
}
// A 2026-07-28 server takes a closed request as the sign to stop.
function cancel(id) {
  const request = unanswered.get(id);
  unanswered.delete(id); // a cancelled request gets no answer
  request?.abort();
}
function reply(message) {
  assay.send(message).catch(() => {}); // Assay has stopped listening
}

let handshake;
remote.onmessage = (message) => {
  if (message.method === undefined) unanswered.delete(message.id);
  // From here on 2025 requests name the agreed version in a header. 2026-07-28 requests carry their own.
  if (message.id === handshake && message.result?.protocolVersion) remote.setProtocolVersion(message.result.protocolVersion);
  reply(message);
};
remote.onerror = (error) => console.error(`relay: ${reason(error)}`);

let delivered = Promise.resolve();
assay.onmessage = (message) => {
  const { id, method } = message;
  const isRequest = method !== undefined && id !== undefined; // not a notification, and not an answer to the server
  if (method === 'initialize') handshake = id;
  const request = new AbortController();
  if (isRequest) unanswered.set(id, request);
  if (method === 'notifications/cancelled') cancel(message.params?.requestId);
  const sent = delivered
    .then(() => remote.send(message, { requestSignal: request.signal,
      onRequestStreamEnd: () => fail(id, 'closed the connection without an answer') }))
    .catch((error) => { if (isRequest) fail(id, reason(error)); });
  // Separate HTTP requests can overtake each other. A notification arrives before what follows it,
  // but a server that takes more than five seconds to accept one does not hold up the rest.
  if (id === undefined) delivered = Promise.race([sent, sleep(5000, undefined, { ref: false })]);
};
assay.onclose = async () => {
  setTimeout(() => process.exit(0), 2000).unref(); // a slow server does not keep the relay alive
  await remote.terminateSession().catch(() => {});
  await remote.close();
};

await remote.start();
await assay.start();
