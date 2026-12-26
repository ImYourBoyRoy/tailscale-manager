// ./src/lib/nav.ts
/* The pages of the app: one list shared by the sidebar, keyboard shortcuts and the command palette. */

import { Activity, Bot, Download, Globe, LayoutDashboard, Monitor, ScrollText, Settings as SettingsIcon, Share2, UserRound } from '@lucide/svelte';
import type { ViewId } from './state/app.svelte';

export interface NavItem {
  id: ViewId;
  label: string;
  icon: typeof Monitor;
}

/** The position in this list is the page's shortcut (Ctrl/Cmd 1 to 9, then 0), so the order must stay. */
export const NAV: NavItem[] = [
  { id: 'overview', label: 'Overview', icon: LayoutDashboard },
  { id: 'devices', label: 'Devices', icon: Monitor },
  { id: 'exitnodes', label: 'Exit nodes', icon: Globe },
  { id: 'settings', label: 'Settings', icon: SettingsIcon },
  { id: 'network', label: 'Network', icon: Activity },
  { id: 'account', label: 'Accounts', icon: UserRound },
  { id: 'updates', label: 'Updates', icon: Download },
  { id: 'agents', label: 'AI agents', icon: Bot },
  { id: 'sharing', label: 'Sharing', icon: Share2 },
  { id: 'policy', label: 'Policy', icon: ScrollText }
];

/** How the sidebar groups the pages. */
export const NAV_GROUPS: { label: string; pages: ViewId[] }[] = [
  { label: 'Tailnet', pages: ['overview', 'devices', 'exitnodes', 'sharing', 'network'] },
  { label: 'Manage', pages: ['account', 'policy', 'agents'] },
  { label: 'App', pages: ['settings', 'updates'] }
];
