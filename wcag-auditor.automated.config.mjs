export default {
  schemaVersion: 1,
  project: { name: 'Tailscale Manager', root: '.' },
  profile: 'wcag22-aaa-target',
  adapters: [
    {
      id: 'svelte-compiler',
      type: 'svelte',
      include: ['src/**/*.svelte'],
      required: true
    },
    {
      id: 'rendered-runtime',
      type: 'command-evidence',
      command: 'python',
      args: ['scripts/wcag_runtime_evidence.py'],
      timeoutMs: 180000,
      maxOutputBytes: 20971520,
      required: true
    }
  ],
  gate: {
    failOnSeverities: ['critical', 'serious', 'moderate', 'minor'],
    failOnOutcomes: ['failed'],
    unresolvedOutcomes: ['cantTell', 'untested'],
    unresolvedEvidence: 'ignore',
    executionErrors: 'error',
    requireApplicableSurface: true
  },
  reporters: [
    { type: 'console' },
    { type: 'json', file: 'automated.json' },
    { type: 'sarif', file: 'automated.sarif' },
    { type: 'junit', file: 'automated.junit.xml' },
    { type: 'html', file: 'automated.html' },
    { type: 'markdown', file: 'automated.md' }
  ],
  suppressions: []
};
