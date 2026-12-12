/**
 * The one primary action of the dashboard (W-C2), chosen by the state of the plan.
 *
 *   work scheduled      "Continue studying"; the Today card names the work;
 *   nothing, lessons in the retry wait: the line names the lesson and the time it opens;
 *   nothing, next course "Start <course>", with the diagnostic beside it (W-C3);
 *   nothing, last course the diagnostic IS the primary action (W-C3).
 *
 * Every branch renders exactly one `.btn-primary`. A screen that ended the last branch with
 * prose alone is the dead end W-C3 exists to forbid.
 */
import { MathName } from '@/components/MathName';
import { num } from '@/lib/format';
import { frontierWaitText } from '@/lib/reopen';
import { daysBetweenIn } from '@/lib/zone';
import type { Busy } from '@/hooks/useBusy';
import type { JourneyCourse, StatusResponse } from '@/api/types';

/** The pieces of "Up next: …", in the order the core reports them. Used only when the Today card lists no set. */
function upNext(status: StatusResponse): string[] {
  const due = num(status.due_reviews);
  const frontier = num(status.frontier);
  const bits: string[] = [];
  if (due) bits.push(`${due} review${due === 1 ? '' : 's'}`);
  if (frontier) bits.push(`${frontier} new lesson${frontier === 1 ? '' : 's'}`);
  if (status.quiz_due) bits.push('a quiz');
  if (status.drill_due) bits.push('speed practice');
  return bits;
}

/** The calendar days from `then` to `now`, by the date in `zone`. Null for a date that does not parse. */
function daysSince(then: string, now: Date, zone: string | null): number | null {
  const at = new Date(then);
  if (Number.isNaN(at.getTime())) return null;
  return Math.max(0, daysBetweenIn(at, now, zone));
}

/** "Last studied: Fractions, 3 days ago." or an empty text before the first answer. */
export function lastStudied(status: StatusResponse, now: Date = new Date()): string {
  const topic = status.last_topic;
  if (!topic || !status.last_active_at) return '';
  const days = daysSince(status.last_active_at, now, status.timezone);
  if (days === null) return '';
  const when = days === 0 ? 'today' : days === 1 ? 'yesterday' : `${days} days ago`;
  return topic.name ? `Last studied: ${topic.name}, ${when}.` : `Last studied: ${when}.`;
}

/** "About 25 minutes" from the summed task budgets, or an empty text when none carries one. */
export function aboutMinutes(status: StatusResponse): string {
  const secs = status.plan_preview?.budget_secs;
  if (typeof secs !== 'number' || !(secs > 0)) return '';
  const minutes = Math.ceil(secs / 60);
  return `About ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`;
}

/** The course after the current one, or null on the last course. */
function nextCourseOf(courses: JourneyCourse[]): JourneyCourse | null {
  const currentIndex = courses.findIndex((c) => c.current);
  // Past the last course, and with no current one, there is nothing after.
  return currentIndex < 0 ? null : courses[currentIndex + 1] ?? null;
}

export interface PrimaryActionProps {
  status: StatusResponse;
  /** Whether the core schedules anything right now. */
  work: boolean;
  busy: Busy;
  startSession: () => Promise<void>;
  enroll: (course: JourneyCourse) => Promise<void>;
  onDiagnostic: () => void;
}

export function PrimaryAction({
  status, work, busy, startSession, enroll, onDiagnostic,
}: PrimaryActionProps) {
  if (work) {
    // The plan of the day shows one time: in the Today card when it lists a set, here if not.
    const bits = status.today?.set.length ? [] : upNext(status);
    const unfinished = status.session_open ? status.plan_preview?.first_topic : null;
    const sub = [
      unfinished?.name ? `Unfinished: ${unfinished.name}.` : '',
      bits.length ? `Up next: ${bits.join(' · ')}.` : '',
      lastStudied(status),
    ].filter(Boolean).join(' ');
    // The Today card gives the time for each item, so the total shows only without that list.
    const minutes = status.today?.set.length ? '' : aboutMinutes(status);
    return (
      <div className="primary-action">
        <button
          type="button"
          className={busy.cls('session', 'btn btn-primary btn-hero')}
          disabled={busy.is('session')}
          onClick={() => busy.run('session', startSession)}
        >
          Continue studying
        </button>
        {sub ? <p className="muted primary-sub"><MathName>{sub}</MathName></p> : null}
        {minutes ? <p className="muted primary-sub">{minutes}</p> : null}
      </div>
    );
  }

  const nextCourse = nextCourseOf(status.courses);
  return (
    <div className="primary-action">
      <p className="caught-up">
        <MathName>
          {status.frontier_wait
            ? frontierWaitText(status.frontier_wait, undefined, status.timezone)
            : 'Nothing is due now.'}
        </MathName>
      </p>
      {nextCourse ? (
        <>
          <button
            type="button"
            className={busy.cls('enroll', 'btn btn-primary btn-hero')}
            disabled={busy.is('enroll')}
            onClick={() => busy.run('enroll', () => enroll(nextCourse))}
          >
            {`Start ${nextCourse.name}`}
          </button>
          {/* W-C3: the diagnostic stays in the open, beside the primary — never
              only inside the closed disclosure below. */}
          <button type="button" className="btn btn-ghost" onClick={onDiagnostic}>
            Answer the starting questions again
          </button>
        </>
      ) : (
        // W-C3, the empty plan with nowhere else to go: the diagnostic IS the
        // primary action. A screen that ends here with prose alone is the dead end
        // this invariant exists to forbid.
        <button type="button" className="btn btn-primary btn-hero" onClick={onDiagnostic}>
          Answer the starting questions again
        </button>
      )}
    </div>
  );
}
