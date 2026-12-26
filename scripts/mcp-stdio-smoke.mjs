// Starts the real program with `--mcp-stdio`, the way an AI client does, and checks that it answers.
// Unit tests cover the protocol; this covers what they cannot: that the built program can talk over
// pipes on this operating system (a Windows release build has no console, for example).
//
//   node scripts/mcp-stdio-smoke.mjs <path to the tailscale-manager binary>
import { spawn } from 'node:child_process';

const binary = process.argv[2];
if (!binary) {
  console.error('usage: node scripts/mcp-stdio-smoke.mjs <binary>');
  process.exit(2);
}

const TIMEOUT_MS = 30_000;
const PROTOCOL = '2025-06-18';
const child = spawn(binary, ['--mcp-stdio'], { stdio: ['pipe', 'pipe', 'inherit'] });
let output = '';

const timer = setTimeout(() => {
  child.kill();
  fail(`no complete answer within ${TIMEOUT_MS / 1000} s`);
}, TIMEOUT_MS);

function fail(reason) {
  console.error(`MCP stdio smoke test failed: ${reason}`);
  if (output) console.error(`output so far:\n${output.slice(0, 2000)}`);
  process.exit(1);
}

child.on('error', (e) => fail(`could not start ${binary}: ${e.message}`));
child.stdin.on('error', (e) => fail(`could not write to the program: ${e.message}`));
child.stdout.setEncoding('utf8');
child.stdout.on('data', (chunk) => (output += chunk));

// Closing stdin must end the program, so its exit is part of the check.
child.on('close', (code) => {
  clearTimeout(timer);
  let replies;
  try {
    replies = new Map(output.split('\n').filter((l) => l.trim()).map((l) => JSON.parse(l)).map((r) => [r.id, r]));
  } catch (e) {
    return fail(`a line on stdout is not JSON (${e.message})`);
  }
  if (code !== 0) fail(`exit code ${code}`);
  const init = replies.get(1)?.result;
  if (init?.protocolVersion !== PROTOCOL) fail(`unexpected initialize reply: ${JSON.stringify(replies.get(1))}`);
  const tools = replies.get(2)?.result?.tools ?? [];
  if (!tools.some((t) => t.name === 'get_status')) fail('get_status is missing from tools/list');
  console.log(`MCP stdio works: ${init.serverInfo?.name} ${init.serverInfo?.version}, ${tools.length} tools`);
});

const messages = [
  { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: { name: 'smoke-test', version: '1' } } },
  { jsonrpc: '2.0', method: 'notifications/initialized' },
  { jsonrpc: '2.0', id: 2, method: 'tools/list' },
];
child.stdin.end(messages.map((m) => JSON.stringify(m) + '\n').join(''));
