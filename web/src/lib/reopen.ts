import type { FrontierWait } from '@/api/types';
import { daysBetweenIn, shortDateIn, timeIn } from '@/lib/zone';

/**
 * "today at 18:04", "tomorrow at 18:04", or "on 14 Oct at 18:04", in `zone` (the zone the
 * status reply reports; the zone of the browser when it is null). Empty for a value that does
 * not parse.
 */
export function reopensText(iso: string, now: Date = new Date(), zone?: string | null): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return '';
  const time = timeIn(at, zone);
  const days = daysBetweenIn(now, at, zone);
  if (days === 0) return `today at ${time}`;
  if (days === 1) return `tomorrow at ${time}`;
  return `on ${shortDateIn(at, zone)} at ${time}`;
}

/** "<Topic name> opens again tomorrow at 18:04. A lesson with too many misses waits one day." */
export function frontierWaitText(wait: FrontierWait, now?: Date, zone?: string | null): string {
  const name = wait.topic.name ?? wait.topic.id;
  const when = reopensText(wait.until, now, zone);
  const opens = when ? `${name} opens again ${when}.` : `${name} opens again soon.`;
  return `${opens} A lesson with too many misses waits one day.`;
}
