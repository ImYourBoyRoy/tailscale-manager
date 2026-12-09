// ./src/lib/about.ts
/* Who made the app and where to find it. One place, so the About dialog, the docs and the package
 * metadata can be checked against the same list. Every link is https (the backend opens https only). */

export interface AboutLink {
  id: string;
  label: string;
  url: string;
  /** What the link is, shown under the label. */
  note: string;
}

export const AUTHOR = 'Roy Dawson IV';

export const ABOUT_LINKS: readonly AboutLink[] = [
  { id: 'website', label: 'imyourboyroy.com', url: 'https://imyourboyroy.com', note: 'Website' },
  { id: 'github', label: 'github.com/ImYourBoyRoy', url: 'https://github.com/ImYourBoyRoy', note: 'GitHub profile' },
  { id: 'repo', label: 'ImYourBoyRoy/tailscale-manager', url: 'https://github.com/ImYourBoyRoy/tailscale-manager', note: 'Source code and releases' },
  { id: 'issues', label: 'Report a problem or suggest a feature', url: 'https://github.com/ImYourBoyRoy/tailscale-manager/issues', note: 'GitHub issues' }
];
