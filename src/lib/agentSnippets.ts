// ./src/lib/agentSnippets.ts
/* The commands and config the AI agents page offers, written for the shell the person actually has. */

import type { Platform } from './platform';

export type SnippetId = 'claude' | 'stdio' | 'json' | 'curl';

const TOKEN_VAR = 'TAILSCALE_MANAGER_MCP_TOKEN';

/** Quotes a program path for the platform's shell; plain names stay as they are. */
export function quoteProgram(path: string, on: Platform): string {
  if (/^[\w./:\\-]+$/.test(path) && !(on !== 'windows' && path.includes('\\'))) return path;
  return on === 'windows' ? `'${path.replaceAll("'", "''")}'` : `'${path.replaceAll("'", `'\\''`)}'`;
}

/** The line that puts the token in the environment of the current terminal. */
export function tokenSetup(token: string, on: Platform): string {
  return on === 'windows' ? `$env:${TOKEN_VAR} = '${token}'` : `export ${TOKEN_VAR}='${token}'`;
}

export function snippet(id: SnippetId, endpoint: string, program: string, on: Platform): string {
  const win = on === 'windows';
  const ref = win ? `$env:${TOKEN_VAR}` : `$${TOKEN_VAR}`;
  const next = win ? ' `\n  ' : ' \\\n  ';
  switch (id) {
    case 'claude':
      return ['claude mcp add --transport http tailscale ' + endpoint, `--header "Authorization: Bearer ${ref}"`].join(next);
    case 'stdio':
      return `claude mcp add tailscale -- ${quoteProgram(program, on)} --mcp-stdio`;
    case 'json':
      return JSON.stringify(
        { mcpServers: { tailscale: { type: 'http', url: endpoint, headers: { Authorization: `Bearer \${${TOKEN_VAR}}` } } } },
        null,
        2
      );
    case 'curl':
      return win
        ? // PowerShell mangles quotes passed to curl.exe, so use its own command.
          [
            `Invoke-RestMethod ${endpoint} -Method Post -ContentType 'application/json'`,
            `-Headers @{ Authorization = "Bearer ${ref}" }`,
            `-Body '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","arguments":{}}}'`
          ].join(next)
        : [
            `curl -s ${endpoint}`,
            `-H "Authorization: Bearer ${ref}"`,
            '-H "Content-Type: application/json"',
            `-d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","arguments":{}}}'`
          ].join(next);
  }
}
