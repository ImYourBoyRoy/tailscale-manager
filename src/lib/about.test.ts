// ./src/lib/about.test.ts
import { describe, expect, it } from 'vitest';
import { ABOUT_LINKS, AUTHOR } from './about';

describe('about links', () => {
  it('are all https, unique and point at the author', () => {
    const urls = ABOUT_LINKS.map((l) => l.url);
    expect(new Set(urls).size).toBe(urls.length);
    for (const u of urls) expect(u.startsWith('https://')).toBe(true);
    expect(urls).toContain('https://imyourboyroy.com');
    expect(urls).toContain('https://github.com/ImYourBoyRoy');
    expect(AUTHOR).toBe('Roy Dawson IV');
  });
});
