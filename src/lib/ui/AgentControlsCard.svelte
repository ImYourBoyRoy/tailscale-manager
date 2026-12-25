<!-- ./src/lib/ui/AgentControlsCard.svelte -->
<!-- What agents may do: read-only mode (the switches for single tools sit in the tools table). Enforced in Rust. -->
<script lang="ts">
  import type { AgentControls } from '../types';
  import Toggle from './Toggle.svelte';

  interface Props {
    controls: AgentControls;
    busy: boolean;
    onchange: (next: AgentControls) => void;
  }
  let { controls, busy, onchange }: Props = $props();
  const off = $derived(controls.disabled_tools.length);
</script>

<section class="card" aria-label="What agents may do">
  <div class="card-head"><h2>What agents may do</h2></div>
  <div class="setting">
    <div class="text">
      <div class="title">Read-only mode</div>
      <div class="desc">Agents can look but not change anything. Tools that change state disappear from their list and are refused if called. Takes effect on the next request.</div>
    </div>
    <Toggle checked={controls.read_only} label="Read-only mode" disabled={busy} onchange={(v) => onchange({ ...controls, read_only: v })} />
  </div>
  <p class="hint card-note">A guard rail for well-behaved agents, not a sandbox. An agent that can run commands as you can still use <span class="mono">tailscale</span> directly. To hold back one you do not trust, keep it away from your shell, run it as another user, and limit it with your tailnet's access rules.</p>
  <div class="setting">
    <div class="text">
      <div class="title">Switched-off tools</div>
      <div class="desc">{off === 0 ? 'You have not switched any tool off. Use the switches in the table below. Sending files is off until you allow it there.' : `${off} tool${off === 1 ? ' is' : 's are'} switched off and hidden from agents.`}</div>
    </div>
    {#if off > 0}<button class="btn sm" disabled={busy} onclick={() => onchange({ ...controls, disabled_tools: [] })}>Turn all back on</button>{/if}
  </div>
</section>
