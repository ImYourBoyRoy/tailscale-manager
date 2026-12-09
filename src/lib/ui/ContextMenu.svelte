<!-- ./src/lib/ui/ContextMenu.svelte
     The right-click menu: one floating role="menu" at the pointer, opened by App.svelte with items that belong
     to the thing clicked and the page open (see contextMenu.ts). Closes on a click elsewhere, Escape, scroll,
     resize or the window losing focus. Arrow keys, Home and End move between items. Visuals reuse .menu. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { ctxMenu } from '../state/contextmenu.svelte';

  let panel: HTMLDivElement | undefined = $state();
  let left = $state(0);
  let top = $state(0);

  const ITEMS = '[role="menuitem"]:not(:disabled)';
  const items = () => (panel ? Array.from(panel.querySelectorAll<HTMLElement>(ITEMS)) : []);

  // Place at the pointer, then pull back inside the window once the size is known.
  $effect(() => {
    if (!ctxMenu.open) return;
    left = ctxMenu.x;
    top = ctxMenu.y;
    void tick().then(() => {
      if (!panel) return;
      const r = panel.getBoundingClientRect();
      left = Math.max(8, Math.min(ctxMenu.x, window.innerWidth - r.width - 8));
      top = Math.max(8, Math.min(ctxMenu.y, window.innerHeight - r.height - 8));
      panel.focus();
    });
  });

  // Listeners exist only while the menu is open.
  $effect(() => {
    if (!ctxMenu.open) return;
    const onPointer = (e: PointerEvent) => {
      if (!panel?.contains(e.target as Node)) ctxMenu.close();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        ctxMenu.close();
      }
    };
    const close = () => ctxMenu.close();
    window.addEventListener('pointerdown', onPointer, true);
    window.addEventListener('keydown', onKey);
    window.addEventListener('resize', close);
    window.addEventListener('blur', close);
    window.addEventListener('scroll', close, true);
    return () => {
      window.removeEventListener('pointerdown', onPointer, true);
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('resize', close);
      window.removeEventListener('blur', close);
      window.removeEventListener('scroll', close, true);
    };
  });

  function onPanelKey(e: KeyboardEvent) {
    const list = items();
    if (list.length === 0) return;
    const i = list.indexOf(document.activeElement as HTMLElement);
    let next: number | null = null;
    if (e.key === 'ArrowDown') next = i < 0 ? 0 : (i + 1) % list.length;
    else if (e.key === 'ArrowUp') next = i < 0 ? list.length - 1 : (i - 1 + list.length) % list.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = list.length - 1;
    else if (e.key === 'Tab') {
      e.preventDefault();
      ctxMenu.close();
      return;
    }
    if (next !== null) {
      e.preventDefault();
      list[next].focus();
    }
  }
</script>

{#if ctxMenu.open}
  <div class="menu" role="menu" tabindex="-1" aria-label="Actions" bind:this={panel} onkeydown={onPanelKey} style:--menu-top="{top}px" style:--menu-left="{left}px">
    {#each ctxMenu.items as item (item.id)}
      {#if item.separator}
        <div class="menu-sep" role="separator"></div>
      {:else}
        <button
          type="button"
          role="menuitem"
          class="menu-item"
          onclick={() => {
            ctxMenu.close();
            item.run?.();
          }}
        >
          <span class="menu-text"><span class="menu-title">{item.label}</span></span>
        </button>
      {/if}
    {/each}
  </div>
{/if}
