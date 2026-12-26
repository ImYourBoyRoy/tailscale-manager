// ./src/lib/platform.ts
/*
 * Which desktop the window runs on, for wording only (shortcut names, which shell a snippet is for).
 * Behaviour that depends on the OS is decided in Rust.
 */

export type Platform = 'linux' | 'macos' | 'windows';

export function platformOf(userAgent: string): Platform {
  if (/Windows/i.test(userAgent)) return 'windows';
  if (/Macintosh|Mac OS X/i.test(userAgent)) return 'macos';
  return 'linux';
}

export const platform: Platform = platformOf(typeof navigator === 'undefined' ? '' : navigator.userAgent);

/** `Ctrl+K`, or `⌘K` on a Mac. */
export const shortcut = (key: string, on: Platform = platform): string => (on === 'macos' ? `⌘${key}` : `Ctrl+${key}`);

/** The key that opens the page at `index` in the sidebar: 1 to 9, then 0 for the tenth. */
export const pageKey = (index: number): string => String((index + 1) % 10);
