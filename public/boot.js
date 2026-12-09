// Applies the saved theme before the app loads, so the opening screen does not flash the wrong colours.
// Same storage key and values as src/lib/state/app.svelte.ts ("system" means: follow the OS, no attribute).
try {
  var t = localStorage.getItem('theme');
  if (t === 'light' || t === 'dark') document.documentElement.setAttribute('data-theme', t);
} catch (e) {
  /* storage unavailable: the OS colours are used */
}
