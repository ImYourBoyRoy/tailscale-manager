import { describe, expect, it } from 'vitest';
import { argsLabel, outcomeLabel, setToolEnabled, toolEnabled } from './agentControls';
import type { AgentActivityEntry, AgentControls } from './types';

const none: AgentControls = { read_only: false, disabled_tools: [], opt_in_tools: ['send_file'], enabled_tools: [] };

describe('agent controls', () => {
  it('switches a tool off and on without duplicates, keeping the list sorted', () => {
    const a = setToolEnabled(none, 'whois', false);
    const b = setToolEnabled(a, 'ping', false);
    const again = setToolEnabled(b, 'whois', false);
    expect(again.disabled_tools).toEqual(['ping', 'whois']);
    expect(toolEnabled(again, 'ping')).toBe(false);
    const back = setToolEnabled(again, 'ping', true);
    expect(back.disabled_tools).toEqual(['whois']);
    expect(toolEnabled(back, 'ping')).toBe(true);
  });

  it('keeps read-only mode when a tool changes and never mutates its input', () => {
    const base: AgentControls = { ...none, read_only: true, disabled_tools: ['ping'] };
    const next = setToolEnabled(base, 'whois', false);
    expect(next.read_only).toBe(true);
    expect(base.disabled_tools).toEqual(['ping']);
  });

  it('keeps an opt-in tool off until it is switched on', () => {
    expect(toolEnabled(none, 'send_file')).toBe(false);
    const on = setToolEnabled(none, 'send_file', true);
    expect(toolEnabled(on, 'send_file')).toBe(true);
    expect(on.disabled_tools).toEqual([]);
    expect(toolEnabled(setToolEnabled(on, 'send_file', false), 'send_file')).toBe(false);
  });

  it('words outcomes and arguments plainly', () => {
    const e: AgentActivityEntry = { time_ms: 0, tool: 'ping', write: false, outcome: 'blocked', arg_names: ['target'], note: '' };
    expect(outcomeLabel(e.outcome)).toMatch(/Refused/);
    expect(outcomeLabel('ok')).toBe('Done');
    expect(outcomeLabel('altered')).toMatch(/outside the app/);
    expect(argsLabel(e)).toBe('target');
    expect(argsLabel({ ...e, arg_names: [] })).toBe('no arguments');
  });
});
