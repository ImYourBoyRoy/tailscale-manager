// Starts the real program from a script: first its command line, then `--mcp-stdio` the way an AI client does.
// No Tailscale is needed: `doctor` must report that it is missing instead of failing in some other way.
// Unit tests cover the protocol; this covers what they cannot: that the built program can talk over
// pipes on this operating system (a Windows release build has no console, for example).
//
//   node scripts/mcp-stdio-smoke.mjs <path to the tailscale-manager binary>
import { spawn, spawnSync } from 'node:child_process';

const binary = process.argv[2];
if (!binary) {
  console.error('usage: node scripts/mcp-stdio-smoke.mjs <binary>');
  process.exit(2);
}

const TIMEOUT_MS = 30_000;

/** Runs one command and checks its exit code and output. */
function expect(args, codes, check) {
  const r = spawnSync(binary, args, { encoding: 'utf8', timeout: TIMEOUT_MS });
  const problem = r.error ? r.error.message : !codes.includes(r.status) ? `exit code ${r.status}` : check(r.stdout, r.stderr);
  if (problem) {
    console.error(`'${args.join(' ')}' failed: ${problem}\nstdout: ${r.stdout}\nstderr: ${r.stderr}`);
    process.exit(1);
  }
}
expect(['--version'], [0], (out) => !/^tailscale-manager \d+\.\d+\.\d+\s*$/.test(out) && 'no version');
expect(['--help'], [0], (out) => !out.includes('doctor') && 'no command list');
expect(['no-such-command'], [2], (_, err) => !err.includes('--help') && 'no hint');
expect(['doctor', '--json'], [0, 1], (out) => !JSON.parse(out).checks.some((c) => c.id === 'cli') && 'no cli check');
console.log('Command line works');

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
  if (!tools.some((t) => t.name === 'get_status' && t.outputSchema)) fail('get_status is missing from tools/list, or has no outputSchema');
  if (tools.some((t) => t.name === 'send_file')) fail('send_file must stay hidden until a person allows it');
  console.log(`MCP stdio works: ${init.serverInfo?.name} ${init.serverInfo?.version}, ${tools.length} tools`);
});

const messages = [
  { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: { name: 'smoke-test', version: '1' } } },
  { jsonrpc: '2.0', method: 'notifications/initialized' },
  { jsonrpc: '2.0', id: 2, method: 'tools/list' },
];
child.stdin.end(messages.map((m) => JSON.stringify(m) + '\n').join(''));
