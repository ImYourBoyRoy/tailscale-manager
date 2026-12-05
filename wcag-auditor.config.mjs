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
    },
    {
      id: 'manual-release-evidence',
      type: 'manual-evidence',
      file: 'wcag-audit/manual-evidence.json',
      required: true
    }
  ],
  gate: {
    failOnSeverities: ['critical', 'serious', 'moderate', 'minor'],
    failOnOutcomes: ['failed'],
    unresolvedOutcomes: ['cantTell', 'untested'],
    unresolvedEvidence: 'error',
    executionErrors: 'error',
    requireApplicableSurface: true
  },
  reporters: [
    { type: 'console' },
    { type: 'json', file: 'full-audit.json' },
    { type: 'sarif', file: 'full-audit.sarif' },
    { type: 'junit', file: 'full-audit.junit.xml' },
    { type: 'html', file: 'full-audit.html' },
    { type: 'markdown', file: 'full-audit.md' }
  ],
  suppressions: []
};
