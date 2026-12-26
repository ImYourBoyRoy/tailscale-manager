import { describe, expect, it } from 'vitest';
import { quoteProgram, snippet, tokenSetup } from './agentSnippets';
import { followLive } from './drafts';
import { pageKey, platformOf, shortcut } from './platform';

const URL = 'http://127.0.0.1:46382/mcp';

describe('platform', () => {
  it('recognises each web view', () => {
    expect(platformOf('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/130')).toBe('windows');
    expect(platformOf('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15')).toBe('macos');
    expect(platformOf('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')).toBe('linux');
  });
  it('names shortcuts the way the OS does', () => {
    expect(shortcut('K', 'macos')).toBe('⌘K');
    expect(shortcut('K', 'windows')).toBe('Ctrl+K');
    expect([0, 8, 9].map(pageKey)).toEqual(['1', '9', '0']);
  });
});

describe('agent snippets', () => {
  it('use the shell of the platform', () => {
    const unix = snippet('claude', URL, 'tailscale-manager', 'linux');
    expect(unix).toContain(' \\\n');
    expect(unix).toContain('Bearer $TAILSCALE_MANAGER_MCP_TOKEN"');
    const win = snippet('claude', URL, 'tailscale-manager', 'windows');
    expect(win).toContain(' `\n');
    expect(win).toContain('Bearer $env:TAILSCALE_MANAGER_MCP_TOKEN"');
    expect(win).not.toContain('\\\n');
    expect(snippet('curl', URL, 'x', 'windows')).toContain('Invoke-RestMethod');
    expect(tokenSetup('abc', 'windows')).toBe("$env:TAILSCALE_MANAGER_MCP_TOKEN = 'abc'");
    expect(tokenSetup('abc', 'macos')).toBe("export TAILSCALE_MANAGER_MCP_TOKEN='abc'");
  });
  it('start this copy of the app, wherever it is', () => {
    expect(snippet('stdio', URL, '/usr/bin/tailscale-manager', 'linux')).toBe('claude mcp add tailscale -- /usr/bin/tailscale-manager --mcp-stdio');
    expect(quoteProgram('/Applications/Tailscale Manager.app/Contents/MacOS/tailscale-manager', 'macos')).toBe("'/Applications/Tailscale Manager.app/Contents/MacOS/tailscale-manager'");
    expect(quoteProgram("/home/o'neil/tsm.AppImage", 'linux')).toBe(`'/home/o'\\''neil/tsm.AppImage'`);
    expect(quoteProgram('C:\\Users\\Al Ice\\tsm.exe', 'windows')).toBe("'C:\\Users\\Al Ice\\tsm.exe'");
    expect(quoteProgram('C:\\Apps\\tsm.exe', 'windows')).toBe('C:\\Apps\\tsm.exe');
  });
  it('keep the JSON config valid', () => {
    expect(JSON.parse(snippet('json', URL, 'x', 'windows')).mcpServers.tailscale.url).toBe(URL);
  });
});

describe('drafts', () => {
  it('follow the live value until the person types', () => {
    expect(followLive({ text: '', seeded: '' }, '10.0.0.0/8', false)).toEqual({ text: '10.0.0.0/8', seeded: '10.0.0.0/8' });
    expect(followLive({ text: 'typing', seeded: 'old' }, 'new', false)).toEqual({ text: 'typing', seeded: 'new' });
  });
  it('never carry text over to another account', () => {
    expect(followLive({ text: 'typed for A', seeded: 'A' }, 'B', true)).toEqual({ text: 'B', seeded: 'B' });
  });
});
