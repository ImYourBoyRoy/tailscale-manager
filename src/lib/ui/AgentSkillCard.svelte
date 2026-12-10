<!-- ./src/lib/ui/AgentSkillCard.svelte -->
<!-- Installs the usage guide as an agent skill. Only one file is written, to the folder shown. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { errorMessage, getAgentSkillStatus, installAgentSkill } from '../tauriApi';
  import { toasts } from '../state/toast.svelte';
  import type { AgentSkillStatus } from '../types';

  let rows = $state<AgentSkillStatus[]>([]);
  let busy = $state<string | null>(null);

  onMount(async () => {
    try {
      rows = await getAgentSkillStatus();
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  });

  async function install(target: AgentSkillStatus['target']) {
    busy = target;
    try {
      rows = await installAgentSkill(target);
      toasts.success('Skill installed');
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      busy = null;
    }
  }

  const verb = (s: AgentSkillStatus['state']) => (s === 'missing' ? 'Install' : s === 'different' ? 'Update' : 'Installed');
</script>

<section class="card" aria-label="Agent skill">
  <div class="card-head"><h2>Teach your agent</h2></div>
  <div class="card-body stack gap-8">
    <p class="muted">
      A short guide that tells an agent how to use these tools safely: read before writing, verify changes, and workflows such as diagnosing a slow device or advertising a subnet route.
      Connected agents can also read it from the server as <span class="mono">tailscale://guide</span>.
    </p>
  </div>
  {#each rows as r (r.target)}
    <div class="setting">
      <div class="text">
        <div class="title">{r.label}</div>
        <div class="desc mono break-anywhere">{r.path}</div>
      </div>
      {#if r.state === 'current'}<span class="badge ok">Up to date</span>{/if}
      <button class="btn sm" disabled={busy !== null || r.state === 'current'} onclick={() => install(r.target)}>{busy === r.target ? 'Installing…' : verb(r.state)}</button>
    </div>
  {/each}
</section>
