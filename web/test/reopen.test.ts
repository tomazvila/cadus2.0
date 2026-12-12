import { describe, expect, it } from 'vitest';
import { frontierWaitText, reopensText } from '@/lib/reopen';

const NOW = new Date(2026, 9, 11, 9, 30);
const time = (d: Date): string =>
  d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });

describe('reopensText', () => {
  it('says today for the same local day', () => {
    const at = new Date(2026, 9, 11, 18, 4);
    expect(reopensText(at.toISOString(), NOW)).toBe(`today at ${time(at)}`);
  });

  it('says tomorrow for the next local day', () => {
    const at = new Date(2026, 9, 12, 0, 5);
    expect(reopensText(at.toISOString(), NOW)).toBe(`tomorrow at ${time(at)}`);
  });

  it('gives the date for a later day', () => {
    const at = new Date(2026, 9, 14, 18, 4);
    const date = at.toLocaleDateString(undefined, { day: 'numeric', month: 'short' });
    expect(reopensText(at.toISOString(), NOW)).toBe(`on ${date} at ${time(at)}`);
  });

  it('is empty for a value that does not parse', () => {
    expect(reopensText('not a time', NOW)).toBe('');
  });
});

describe('reopensText in the reported zone', () => {
  // 09:30 UTC on 2026-10-11 is 23:30 on the 11th in Kiritimati (UTC+14).
  const now = new Date('2026-10-11T09:30:00Z');
  // 23:30 UTC the same day is 13:30 on the 12th in Kiritimati.
  const at = '2026-10-11T23:30:00Z';

  it('counts the days in the zone the status reports', () => {
    expect(reopensText(at, now, 'UTC')).toMatch(/^today at 11:30/);
    expect(reopensText(at, now, 'Pacific/Kiritimati')).toMatch(/^tomorrow at 0?1:30/);
  });

  it('falls back to the zone of the browser for a null or unknown name', () => {
    expect(reopensText(at, now, null)).toBe(reopensText(at, now));
    expect(reopensText(at, now, 'Nowhere/City')).toBe(reopensText(at, now));
  });

  it('gives the wait line the same zone', () => {
    const wait = { topic: { id: 'frac', name: 'Fractions' }, until: at };
    expect(frontierWaitText(wait, now, 'Pacific/Kiritimati')).toContain('opens again tomorrow at');
  });
});

describe('frontierWaitText', () => {
  const at = new Date(2026, 9, 12, 18, 4);
  it('names the lesson and the time', () => {
    const wait = { topic: { id: 'frac', name: 'Fractions' }, until: at.toISOString() };
    expect(frontierWaitText(wait, NOW)).toBe(
      `Fractions opens again tomorrow at ${time(at)}. A lesson with too many misses waits one day.`,
    );
  });

  it('writes the sentence without a name, never with the topic id', () => {
    const wait = { topic: { id: 'frac', name: null }, until: at.toISOString() };
    expect(frontierWaitText(wait, NOW)).toContain('The lesson opens again tomorrow');
    expect(frontierWaitText(wait, NOW)).not.toContain('frac');
  });
});
