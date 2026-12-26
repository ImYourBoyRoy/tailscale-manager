<!-- ./src/lib/ui/Menu.svelte
     Reusable dropdown menu: trigger button + floating role="menu" panel.
     - Open/close state, click-outside, Escape (focus returns to the trigger), Tab closes.
     - Arrow Up/Down, Home/End move between items; ArrowDown/ArrowUp on the trigger opens it.
     - Items are plain <button role="menuitem|menuitemradio"> elements rendered by the caller; call `close()`
       from the children snippet after an action.
     - Placement: JS measures the trigger and only sets --menu-top / --menu-right|left (style: directives);
       all visuals live in src/styles/components.css (.menu*). No Popover API, no inline style attributes. -->
<script lang="ts">
  import { tick, type Snippet } from 'svelte';

  interface Api {
    close: (restoreFocus?: boolean) => void;
  }
  interface Props {
    /** Accessible name of the menu panel. */
    label: string;
    /** Accessible name of the trigger button. */
    triggerLabel: string;
    /** Classes of the trigger button, e.g. "btn sm". */
    triggerClass?: string;
    disabled?: boolean;
    /** Which trigger edge the panel lines up with. */
    align?: 'end' | 'start';
    /** Visible content of the trigger button. */
    trigger: Snippet;
    /** Menu items. */
    children: Snippet<[Api]>;
  }
  let { label, triggerLabel, triggerClass = 'btn sm', disabled = false, align = 'end', trigger, children }: Props = $props();

  const uid = $props.id();
  let open = $state(false);
  let button: HTMLButtonElement | undefined = $state();
  let panel: HTMLDivElement | undefined = $state();
  let top = $state(0);
  let edge = $state(0);

  const ITEMS = '[role="menuitem"]:not(:disabled), [role="menuitemradio"]:not(:disabled), [role="menuitemcheckbox"]:not(:disabled)';
  const items = () => (panel ? Array.from(panel.querySelectorAll<HTMLElement>(ITEMS)) : []);

  function place() {
    if (!button) return;
    const r = button.getBoundingClientRect();
    const h = panel?.offsetHeight ?? 0;
    const w = panel?.offsetWidth ?? 0;
    // Below the trigger, or above it when there is no room; never outside the window.
    const below = r.bottom + 4;
    top = below + h > window.innerHeight - 8 ? Math.max(8, r.top - 4 - h) : below;
    const wanted = align === 'end' ? window.innerWidth - r.right : r.left;
    edge = Math.max(8, Math.min(wanted, window.innerWidth - w - 8));
  }

  async function show(focus: 'first' | 'last' = 'first') {
    if (disabled) return;
    place();
    open = true;
    await tick();
    place(); // again, now that its size is known
    const list = items();
    (focus === 'last' ? list[list.length - 1] : list[0])?.focus({ preventScroll: true });
  }

  function close(restoreFocus = true) {
    if (!open) return;
    open = false;
    if (restoreFocus) button?.focus();
  }

  function onTriggerKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) void show(e.key === 'ArrowUp' ? 'last' : 'first');
    }
  }

  function onPanelKey(e: KeyboardEvent) {
    const list = items();
    if (list.length === 0) return;
    const i = list.indexOf(document.activeElement as HTMLElement);
    let next: number | null = null;
    if (e.key === 'ArrowDown') next = (i + 1) % list.length;
    else if (e.key === 'ArrowUp') next = i < 0 ? list.length - 1 : (i - 1 + list.length) % list.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = list.length - 1;
    else if (e.key === 'Tab') {
      e.preventDefault();
      close();
      return;
    }
    if (next !== null) {
      e.preventDefault();
      list[next].focus();
    }
  }

  // Listeners exist only while the menu is open.
  $effect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!panel?.contains(t) && !button?.contains(t)) close(false);
    };
    const onEsc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close();
      }
    };
    // The panel is fixed to the window: once the list under it scrolls it would point at the wrong row.
    const onScroll = (e: Event) => {
      if (!panel?.contains(e.target as Node)) close(false);
    };
    window.addEventListener('pointerdown', onPointer, true);
    window.addEventListener('keydown', onEsc);
    window.addEventListener('resize', place);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('pointerdown', onPointer, true);
      window.removeEventListener('keydown', onEsc);
      window.removeEventListener('resize', place);
    };
  });

  // A disabled trigger cannot keep a menu open.
  $effect(() => {
    if (disabled && open) close(false);
  });
</script>

<button
  bind:this={button}
  type="button"
  class={triggerClass}
  aria-haspopup="menu"
  aria-expanded={open}
  aria-controls={open ? `${uid}-menu` : undefined}
  aria-label={triggerLabel}
  {disabled}
  onclick={() => (open ? close() : void show())}
  onkeydown={onTriggerKey}
>
  {@render trigger()}
</button>

{#if open}
  <div
    id="{uid}-menu"
    class="menu"
    role="menu"
    tabindex="-1"
    aria-label={label}
    bind:this={panel}
    onkeydown={onPanelKey}
    style:--menu-top="{top}px"
    style:--menu-right={align === 'end' ? `${edge}px` : undefined}
    style:--menu-left={align === 'start' ? `${edge}px` : undefined}
  >
    {@render children({ close })}
  </div>
{/if}
