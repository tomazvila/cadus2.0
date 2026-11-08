/**
 * The time zone of the learner (D-TZ1).
 *
 * The server owns the day. It counts "today", the streak and the study days in the zone it
 * stored for the learner. The words on screen ("today", "yesterday", "tomorrow at 18:04")
 * count days in that same zone. When no zone is stored yet, or the stored name is not a
 * zone this browser knows, they use the zone of the browser.
 */

/** The IANA name of the zone of this browser, or null when the browser reports none. */
export function browserZone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || null;
  } catch {
    return null;
  }
}

/** The zone name when this browser knows it, else undefined (the zone of the browser). */
export function knownZone(name: string | null | undefined): string | undefined {
  if (!name) return undefined;
  try {
    new Intl.DateTimeFormat('en-US', { timeZone: name });
    return name;
  } catch {
    return undefined;
  }
}

/** The calendar day of `d` in `zone`, as a number that compares by day. */
export function dayNumberIn(d: Date, zone?: string | null): number {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: knownZone(zone),
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
  }).formatToParts(d);
  const pick = (type: string): number => Number(parts.find((p) => p.type === type)?.value);
  return Date.UTC(pick('year'), pick('month') - 1, pick('day'));
}

/** The calendar days from `then` to `now` in `zone`. */
export function daysBetweenIn(then: Date, now: Date, zone?: string | null): number {
  return Math.round((dayNumberIn(now, zone) - dayNumberIn(then, zone)) / 86_400_000);
}

/** "18:04" in `zone`. */
export function timeIn(d: Date, zone?: string | null): string {
  return d.toLocaleTimeString(undefined, {
    hour: '2-digit',
    minute: '2-digit',
    timeZone: knownZone(zone),
  });
}

/** "14 Oct" in `zone`. */
export function shortDateIn(d: Date, zone?: string | null): string {
  return d.toLocaleDateString(undefined, {
    day: 'numeric',
    month: 'short',
    timeZone: knownZone(zone),
  });
}
