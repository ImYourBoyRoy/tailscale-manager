// ./src/lib/state/contextmenu.svelte.ts
/* The single open right-click menu: where it is and what it holds. Built by App.svelte, drawn by ui/ContextMenu.svelte. */

import type { MenuItem } from '../contextMenu';

class ContextMenuState {
  open = $state(false);
  x = $state(0);
  y = $state(0);
  items = $state<MenuItem[]>([]);

  show(x: number, y: number, items: MenuItem[]) {
    this.x = x;
    this.y = y;
    this.items = items;
    this.open = true;
  }

  close() {
    this.open = false;
  }
}

export const ctxMenu = new ContextMenuState();
