export default {
  schemaVersion: 1,
  project: { name: 'Tailscale Manager', root: '.' },
  profile: 'wcag22-aa',
  adapters: [{ type: 'svelte', include: ['src/**/*.svelte'], required: true }],
  reporters: [
    { type: 'console' },
    { type: 'json', file: 'static.json' },
    { type: 'html', file: 'static.html' }
  ]
};
