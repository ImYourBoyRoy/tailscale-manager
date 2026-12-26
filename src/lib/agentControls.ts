// ./src/lib/agentControls.ts
/*
 * Pure helpers for the agent controls UI. Rust decides what an agent may do; these only edit the
 * stored choice and word the activity record.
 */

import type { AgentActivityEntry, AgentControls } from './types';

/** A tool is allowed unless it is switched off; an opt-in tool only when it is switched on. (Read-only mode hides write tools separately.) */
export const toolEnabled = (c: AgentControls, name: string): boolean =>
  !c.disabled_tools.includes(name) && (!c.opt_in_tools.includes(name) || c.enabled_tools.includes(name));

/** The controls with one tool switched on or off; the list stays sorted and free of duplicates. */
export function setToolEnabled(c: AgentControls, name: string, enabled: boolean): AgentControls {
  const rest = c.disabled_tools.filter((t) => t !== name);
  if (c.opt_in_tools.includes(name)) {
    const others = c.enabled_tools.filter((t) => t !== name);
    return { ...c, disabled_tools: rest, enabled_tools: enabled ? [...others, name].sort() : others };
  }
  return { ...c, disabled_tools: enabled ? rest : [...rest, name].sort() };
}

const OUTCOME_LABELS: Record<AgentActivityEntry['outcome'], string> = {
  ok: 'Done',
  error: 'Failed',
  blocked: 'Refused by your settings',
  altered: 'Settings changed outside the app'
};
export const outcomeLabel = (o: AgentActivityEntry['outcome']): string => OUTCOME_LABELS[o];

/** `target, limit` or `no arguments`: only argument names are ever recorded, never values. */
export const argsLabel = (e: AgentActivityEntry): string => (e.arg_names.length ? e.arg_names.join(', ') : 'no arguments');
