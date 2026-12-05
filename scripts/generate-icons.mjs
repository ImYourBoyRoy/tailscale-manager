// ./scripts/generate-icons.mjs
/*
 * Regenerates every icon from the two SVG sources in src-tauri/icons/:
 *   icon.svg           full-colour app mark  -> bundle icons (png/ico/icns), favicon
 *   tray-*.svg         tray status variants  -> tray-*.png (template = black+alpha for the macOS menu bar)
 * Run with: npm run icons
 */
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const icons = 'src-tauri/icons';
const shell = process.platform === 'win32';
const tauriIcon = (source, out) =>
  execFileSync('npx', ['tauri', 'icon', source, ...(out ? ['-o', out] : [])], { stdio: 'inherit', shell });

// 1. Main bundle icons (desktop only: drop the mobile sets the CLI also emits).
tauriIcon(`${icons}/icon.svg`);
for (const dir of ['android', 'ios']) rmSync(join(icons, dir), { recursive: true, force: true });

// 2. Favicon for the web UI shares the exact same artwork.
copyFileSync(`${icons}/icon.svg`, 'public/favicon.svg');

// 3. Tray images (status variants). Rendered through a scratch dir so they never overwrite the main set.
//    macOS uses the two black "template" images; Linux and Windows use the coloured ones.
const tray = ['tray-template', 'tray-template-off', 'tray-on', 'tray-off', 'tray-attention'];
const tmp = mkdtempSync(join(tmpdir(), 'tray-icons-'));
try {
  for (const name of tray) {
    tauriIcon(`${icons}/${name}.svg`, tmp);
    copyFileSync(join(tmp, '64x64.png'), `${icons}/${name}.png`);
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
console.log('Icons regenerated.');
