// ./src/lib/state/toast.svelte.ts
/* Lightweight toast queue (replaces ad-hoc inline status strings). */

export type ToastKind = 'success' | 'error' | 'info';

export interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
}

class ToastStore {
  items = $state<Toast[]>([]);
  #next = 1;

  push(kind: ToastKind, message: string, ms?: number) {
    const id = this.#next++;
    this.items.push({ id, kind, message });
    // Errors stay longer so they can be read; screen readers get them via role=status/alert.
    setTimeout(() => this.dismiss(id), ms ?? (kind === 'error' ? 9000 : 4500));
  }

  success(message: string) {
    this.push('success', message);
  }
  error(message: string) {
    this.push('error', message);
  }
  info(message: string) {
    this.push('info', message);
  }

  dismiss(id: number) {
    this.items = this.items.filter((t) => t.id !== id);
  }
}

export const toasts = new ToastStore();
