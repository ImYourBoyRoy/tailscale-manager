#!/usr/bin/env node
import fs from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { build } = require('esbuild');
const svelte = require('svelte/compiler');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const outdir = path.join(root, '.wcag-runtime');

const iconNames = new Set();
for (const file of await walk(path.join(root, 'src'))) {
  if (!file.endsWith('.svelte')) continue;
  const source = await fs.readFile(file, 'utf8');
  for (const match of source.matchAll(/import\s*\{([\s\S]*?)\}\s*from\s*['"]@lucide\/svelte['"]/g)) {
    for (const item of match[1].split(',')) {
      const name = item.trim().split(/\s+as\s+/)[0];
      if (/^[A-Za-z_$][\w$]*$/.test(name)) iconNames.add(name);
    }
  }
}

const iconSource = `<script>let { size = 24, ...rest } = $props();</script><span aria-hidden="true" {...rest} style:display="inline-block" style:width={size + 'px'} style:height={size + 'px'}></span>`;
const iconCompiled = svelte.compile(iconSource, { filename: 'AuditIcon.svelte', generate: 'client', css: 'injected' }).js.code
  .replace('export default function AuditIcon', 'function AuditIcon');
const iconExports = `\nexport { ${[...iconNames].sort().map((name) => `AuditIcon as ${name}`).join(', ')} };\n`;

await fs.rm(outdir, { recursive: true, force: true });
await fs.mkdir(outdir, { recursive: true });

await build({
  absWorkingDir: root,
  entryPoints: ['src/main.ts'],
  bundle: true,
  outdir,
  entryNames: 'app',
  format: 'esm',
  platform: 'browser',
  target: ['chrome120'],
  define: { 'import.meta.env.DEV': 'false' },
  conditions: ['browser', 'svelte'],
  sourcemap: false,
  logLevel: 'info',
  plugins: [
    {
      name: 'missing-runtime-shims',
      setup(buildApi) {
        buildApi.onResolve({ filter: /^clsx$/ }, () => ({ path: 'clsx-shim', namespace: 'audit-shim' }));
        buildApi.onLoad({ filter: /^clsx-shim$/, namespace: 'audit-shim' }, () => ({
          contents: `export function clsx(...values) {\n  const output = [];\n  const add = (value) => {\n    if (!value) return;\n    if (typeof value === 'string' || typeof value === 'number') output.push(String(value));\n    else if (Array.isArray(value)) value.forEach(add);\n    else if (typeof value === 'object') for (const [key, enabled] of Object.entries(value)) if (enabled) output.push(key);\n  };\n  values.forEach(add);\n  return output.join(' ');\n}\nexport default clsx;`,
          loader: 'js'
        }));
      }
    },
    {
      name: 'lucide-audit-stub',
      setup(buildApi) {
        buildApi.onResolve({ filter: /^@lucide\/svelte$/ }, () => ({ path: 'lucide-audit-stub', namespace: 'audit' }));
        buildApi.onLoad({ filter: /.*/, namespace: 'audit' }, () => ({ contents: iconCompiled + iconExports, loader: 'js', resolveDir: root }));
      }
    },
    {
      name: 'svelte-audit-compiler',
      setup(buildApi) {
        buildApi.onLoad({ filter: /\.svelte$/ }, async ({ path: filename }) => {
          const source = await fs.readFile(filename, 'utf8');
          const compiled = svelte.compile(source, {
            filename,
            generate: 'client',
            css: 'injected',
            dev: false,
            warningFilter: () => true
          });
          return {
            contents: compiled.js.code,
            loader: 'js',
            resolveDir: path.dirname(filename),
            warnings: compiled.warnings.map((warning) => ({ text: `${warning.code}: ${warning.message}` }))
          };
        });
      }
    }
  ]
});

// The audit runtime is intentionally self-contained. Remote web-font imports
// create offline console errors and are not required to exercise the UI states.
const cssPath = path.join(outdir, 'app.css');
const css = await fs.readFile(cssPath, 'utf8');
const offlineCss = css.replace(/@import\s+(?:url\()?['"]?https:\/\/fonts\.googleapis\.com[^;)]*['"]?\)?;?/gi, '');
await fs.writeFile(cssPath, offlineCss);

await fs.writeFile(path.join(outdir, 'index.html'), `<!doctype html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>Tailscale Manager WCAG Runtime</title>
<link rel="stylesheet" href="./app.css" />
</head>
<body><div id="app"></div><script type="module" src="./app.js"></script></body>
</html>\n`);

console.log(outdir);

async function walk(directory) {
  const results = [];
  for (const entry of await fs.readdir(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) results.push(...await walk(full));
    else results.push(full);
  }
  return results;
}
