// ./src/lib/agentControls.ts
/*
 * Pure helpers for the agent controls UI. Rust decides what an agent may do; these only edit the
 * stored choice and word the activity record.
 */

import type { AgentActivityEntry, AgentControls } from './types';

/** A tool is allowed unless it is switched off. (Read-only mode hides write tools separately.) */
export const toolEnabled = (c: AgentControls, name: string): boolean => !c.disabled_tools.includes(name);

/** The controls with one tool switched on or off; the list stays sorted and free of duplicates. */
export function setToolEnabled(c: AgentControls, name: string, enabled: boolean): AgentControls {
  const rest = c.disabled_tools.filter((t) => t !== name);
  return { ...c, disabled_tools: enabled ? rest : [...rest, name].sort() };
}

export const outcomeLabel = (o: AgentActivityEntry['outcome']): string => (o === 'ok' ? 'Done' : o === 'blocked' ? 'Refused by your settings' : 'Failed');

/** `target, limit` or `no arguments`: only argument names are ever recorded, never values. */
export const argsLabel = (e: AgentActivityEntry): string => (e.arg_names.length ? e.arg_names.join(', ') : 'no arguments');
