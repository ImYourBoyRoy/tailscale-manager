<!-- ./src/lib/views/Agents.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { Play, Eye, EyeOff } from '@lucide/svelte';
  import { errorMessage, getAgentControls, getMcpInfo, listMcpTools, mcpLocalCall, setAgentControls } from '../tauriApi';
  import { setToolEnabled, toolEnabled } from '../agentControls';
  import { toasts } from '../state/toast.svelte';
  import type { AgentControls, McpInfo, McpTool } from '../types';
  import AgentActivityCard from '../ui/AgentActivityCard.svelte';
  import AgentControlsCard from '../ui/AgentControlsCard.svelte';
  import AgentSkillCard from '../ui/AgentSkillCard.svelte';
  import CopyButton from '../ui/CopyButton.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import Toggle from '../ui/Toggle.svelte';

  /** The server's own tool list (Rust owns it). */
  let tools = $state<McpTool[]>([]);
  const isWrite = (t: McpTool) => t.annotations?.readOnlyHint === false;
  /** First sentence, without the WRITE: marker (the badge says it). */
  const summary = (t: McpTool) => (t.description.replace(/^WRITE:\s*/, '').split(/\.\s/)[0] ?? '').replace(/\.$/, '');

  /** Starting arguments for the tester: required fields filled with an empty value of the right type. */
  function exampleArgs(t: McpTool | undefined): string {
    if (!t) return '{}';
    if (t.name === 'get_logs') return '{ "limit": 50 }';
    if (t.name === 'set_prefs') return '{ "accept_routes": true }';
    const props = t.inputSchema?.properties ?? {};
    const sample = Object.fromEntries(
      (t.inputSchema?.required ?? []).map((k) => [k, props[k]?.type === 'boolean' ? false : props[k]?.type === 'array' ? [] : ''])
    );
    return JSON.stringify(sample);
  }

  let controls = $state<AgentControls>({ read_only: false, disabled_tools: [] });
  let controlsBusy = $state(false);

  async function saveControls(next: AgentControls) {
    controlsBusy = true;
    try {
      controls = await setAgentControls(next);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      controlsBusy = false;
    }
  }

  let info = $state<McpInfo | null>(null);
  let reveal = $state(false);
  let tool = $state('get_status');
  let args = $state('{}');
  let output = $state('');
  let running = $state(false);
  let snippetTab = $state<'claude' | 'stdio' | 'json' | 'curl'>('claude');

  onMount(async () => {
    info = await getMcpInfo();
    try {
      controls = await getAgentControls();
      tools = await listMcpTools();
    } catch (e) {
      output = errorMessage(e);
    }
  });

  $effect(() => {
    args = exampleArgs(tools.find((t) => t.name === tool));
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

  <AgentControlsCard {controls} busy={controlsBusy} onchange={saveControls} />

  <section class="card" aria-label="Available tools">
    <div class="card-head"><h2>Tools</h2></div>
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th scope="col">Tool</th><th scope="col">What it does</th><th scope="col">Kind</th><th scope="col">Allowed</th></tr></thead>
        <tbody>
          {#each tools as t (t.name)}
            <tr>
              <td class="nowrap"><span class="mono">{t.name}</span></td>
              <td class="muted">{summary(t)}</td>
              <td>{#if isWrite(t)}<span class="badge warn">Changes state</span>{#if controls.read_only}<div class="hint">Hidden by read-only mode</div>{/if}{:else}<span class="badge">Read-only</span>{/if}</td>
              <td><Toggle checked={toolEnabled(controls, t.name)} label={`Allow ${t.name}`} disabled={controlsBusy} onchange={(v) => saveControls(setToolEnabled(controls, t.name, v))} /></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </section>

  <div class="cols-2">
    <section class="card" aria-label="Tool tester">
      <div class="card-head"><h2>Try a tool</h2></div>
      <div class="card-body stack gap-12">
        <div class="field">
          <label for="tool">Tool</label>
          <select id="tool" class="select form-input" bind:value={tool}>
            {#each tools as t (t.name)}<option value={t.name}>{t.name}{isWrite(t) ? ' (changes state)' : ''}</option>{/each}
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
    <AgentSkillCard />
  </div>

  <AgentActivityCard />
</div>
