<!-- ./src/lib/views/Agents.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { Play, Eye, EyeOff } from '@lucide/svelte';
  import { errorMessage, getMcpInfo, mcpLocalCall } from '../tauriApi';
  import type { McpInfo } from '../types';
  import CopyButton from '../ui/CopyButton.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  const TOOLS = [
    { name: 'get_status', write: false, desc: 'Connection state, addresses, tailnet and account' },
    { name: 'list_peers', write: false, desc: 'Every device with online state, IPs, OS and key expiry' },
    { name: 'run_netcheck', write: false, desc: 'NAT, UDP and DERP relay latency diagnostics' },
    { name: 'get_logs', write: false, desc: 'Recent manager and CLI activity (auth keys are masked)' },
    { name: 'list_accounts', write: false, desc: 'Accounts signed in on this device and which is active' },
    { name: 'connect', write: true, desc: 'Bring Tailscale online' },
    { name: 'disconnect', write: true, desc: 'Take Tailscale offline' },
    { name: 'switch_account', write: true, desc: 'Switch the active account (one is connected at a time)' },
    { name: 'set_exit_node', write: true, desc: 'Route traffic through an exit node, or clear it' }
  ];

  let info = $state<McpInfo | null>(null);
  let reveal = $state(false);
  let tool = $state('get_status');
  let args = $state('{}');
  let output = $state('');
  let running = $state(false);
  let snippetTab = $state<'claude' | 'stdio' | 'json' | 'curl'>('claude');

  onMount(async () => (info = await getMcpInfo()));

  $effect(() => {
    args = tool === 'set_exit_node' ? '{ "exit_node": "" }' : tool === 'get_logs' ? '{ "limit": 50 }' : '{}';
  });

  const endpoint = $derived(info?.endpoint ?? 'http://127.0.0.1:46382/mcp');
  const snippet = $derived(
    snippetTab === 'claude'
      ? `claude mcp add --transport http tailscale ${endpoint} \\\n  --header "Authorization: Bearer $TAILSCALE_MANAGER_MCP_TOKEN"`
      : snippetTab === 'stdio'
        ? `# No window and no token needed: the client starts the server itself (Linux and macOS).\nclaude mcp add tailscale -- tailscale-manager --mcp-stdio`
        : snippetTab === 'json'
        ? JSON.stringify({ mcpServers: { tailscale: { type: 'http', url: endpoint, headers: { Authorization: 'Bearer ${TAILSCALE_MANAGER_MCP_TOKEN}' } } } }, null, 2)
        : `curl -s ${endpoint} \\\n  -H "Authorization: Bearer $TAILSCALE_MANAGER_MCP_TOKEN" \\\n  -H "Content-Type: application/json" \\\n  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","arguments":{}}}'`
  );

  async function run() {
    running = true;
    try {
      const parsed = JSON.parse(args || '{}');
      output = JSON.stringify(await mcpLocalCall('tools/call', { name: tool, arguments: parsed }), null, 2);
    } catch (e) {
      output = e instanceof SyntaxError ? `Arguments are not valid JSON: ${e.message}` : errorMessage(e);
    } finally {
      running = false;
    }
  }
</script>

<div class="page">
  <PageHeader title="AI agents" subtitle="A local Model Context Protocol server lets tools like Claude inspect and control your tailnet." />

  {#if info && !info.listening}
    <div class="banner warn" role="status">
      <div class="grow"><strong>The agent server isn't running.</strong> <span class="muted break-anywhere">{info.error ?? 'It has not started yet.'}</span></div>
    </div>
  {/if}

  <section class="card" aria-label="Connection details">
    <div class="card-head"><h2>Connection</h2>{#if info?.listening}<span class="badge ok"><span class="dot ok"></span> Listening on 127.0.0.1</span>{:else}<span class="badge warn">Not listening</span>{/if}</div>
    <div class="card-body">
      <dl class="kv">
        <dt>Endpoint</dt>
        <dd><span class="mono">{endpoint}</span><CopyButton value={endpoint} label="Copy endpoint URL" /></dd>
        <dt>Bearer token</dt>
        <dd>
          <span class="mono break-anywhere">{reveal ? (info?.token ?? '') : '•'.repeat(32)}</span>
          <button class="btn ghost icon sm" aria-label={reveal ? 'Hide token' : 'Reveal token'} aria-pressed={reveal} onclick={() => (reveal = !reveal)}>{#if reveal}<EyeOff size={14} />{:else}<Eye size={14} />{/if}</button>
          <CopyButton value={info?.token ?? ''} label="Copy bearer token" />
        </dd>
      </dl>
      <p class="hint mt-10">Only processes on this computer can connect, and every request must present the token. Browsers are always refused. Anyone holding the token can use the write tools below.</p>
    </div>
  </section>

  <section class="card" aria-label="Connect an agent">
    <div class="card-head">
      <h2>Connect an agent</h2>
      <div class="segmented" role="group" aria-label="Snippet format">
        {#each [['claude', 'Claude Code'], ['stdio', 'stdio'], ['json', 'JSON config'], ['curl', 'curl']] as const as [id, label] (id)}
          <button type="button" aria-pressed={snippetTab === id} onclick={() => (snippetTab = id)}>{label}</button>
        {/each}
      </div>
    </div>
    <div class="card-body stack gap-10">
      <p class="muted">Export the token as <span class="mono">TAILSCALE_MANAGER_MCP_TOKEN</span> in the agent's environment, then:</p>
      <div class="code-wrap"><pre class="code">{snippet}</pre><div class="code-copy"><CopyButton value={snippet} label="Copy snippet" /></div></div>
    </div>
  </section>

  <div class="cols-2">
    <section class="card" aria-label="Available tools">
      <div class="card-head"><h2>Tools</h2></div>
      <div class="table-wrap">
        <table class="table">
          <tbody>
            {#each TOOLS as t (t.name)}
              <tr>
                <td class="nowrap"><span class="mono">{t.name}</span></td>
                <td class="muted">{t.desc}</td>
                <td>{#if t.write}<span class="badge warn">Changes state</span>{:else}<span class="badge">Read-only</span>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>

    <section class="card" aria-label="Tool tester">
      <div class="card-head"><h2>Try a tool</h2></div>
      <div class="card-body stack gap-12">
        <div class="field">
          <label for="tool">Tool</label>
          <select id="tool" class="select form-input" bind:value={tool}>
            {#each TOOLS as t (t.name)}<option value={t.name}>{t.name}{t.write ? ' (changes state)' : ''}</option>{/each}
          </select>
        </div>
        <div class="field">
          <label for="args">Arguments (JSON)</label>
          <textarea id="args" class="input mono" rows="3" bind:value={args}></textarea>
        </div>
        <div><button class="btn primary" onclick={run} disabled={running}><Play size={14} /> {running ? 'Running…' : 'Run'}</button></div>
        {#if output}<pre class="code" aria-label="Result" aria-live="polite">{output}</pre>{/if}
      </div>
    </section>
  </div>
</div>
