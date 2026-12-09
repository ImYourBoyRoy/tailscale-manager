// ./src/main.ts
// Styles are linked from index.html so the opening screen is styled before this script runs.
import App from './App.svelte';
import { mount } from 'svelte';

// Dev-only: `?view=<id>&theme=light|dark|system&collapsed=1` seed the same localStorage keys the app
// persists, so every page and theme can be opened (and screenshotted) from a plain URL.
if (import.meta.env.DEV) {
  try {
    const q = new URLSearchParams(window.location.search);
    const view = q.get('view');
    const theme = q.get('theme');
    const collapsed = q.get('collapsed');
    if (view) localStorage.setItem('view', view);
    if (theme === 'light' || theme === 'dark' || theme === 'system') localStorage.setItem('theme', theme);
    if (collapsed !== null) localStorage.setItem('sidebar', collapsed === '1' ? 'collapsed' : 'expanded');
  } catch {
    /* storage unavailable: dev helper is best-effort */
  }
}

const app = mount(App, {
  target: document.getElementById('app')!,
});

// The opening screen has done its job.
document.getElementById('boot')?.remove();

export default app;
