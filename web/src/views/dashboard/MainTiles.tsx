/** The plain lines under the main button of the status card: the streak, the finish day, and an unmarked answer. */
import { num } from '@/lib/format';
import type { StatusResponse } from '@/api/types';

/** The one muted line about the streak, when the streak needs it. A day counts when its points reach the daily goal. */
export function streakNote(streak: number, due: number, today: number, goal: number): string | null {
  if (goal <= 0 || today >= goal) return null;
  if (streak === 0) {
    return due > 0 ? `Reach your daily goal of ${goal} points today to start a streak.` : null;
  }
  const days = `${streak} ${streak === 1 ? 'day' : 'days'}`;
  if (today <= 0) return `Reach your daily goal of ${goal} points today to keep your streak at ${days}.`;
  const left = goal - today;
  return left === 1
    ? `1 more point today keeps your streak at ${days}.`
    : `${left} more points today keep your streak at ${days}.`;
}

export interface StatusNotesProps {
  status: StatusResponse;
  finishBy: string;
  finishTitle: string;
}

export function StatusNotes({ status, finishBy, finishTitle }: StatusNotesProps) {
  const due = num(status.due_reviews);
  const streak = num(status.xp.streak_days);
  const ungraded = num(status.ungraded);
  const note = streakNote(streak, due, num(status.xp.today), num(status.xp.goal));
  // The streak note states the streak, so the plain figure shows only without the note.
  // A finish day shows only when the service reports one inside the horizon.
  const hasFinish = finishBy !== '—';
  return (
    <>
      {note ? <p className="muted small tile-note">{note}</p> : null}
      {!note || hasFinish ? (
        <p className="muted small tile-note">
          {note ? null : (
            <span title="Days in a row that reached your daily goal.">{`Day streak: ${streak}`}</span>
          )}
          {!note && hasFinish ? ' · ' : null}
          {hasFinish ? <span title={finishTitle}>{`Finish by: ${finishBy}`}</span> : null}
        </p>
      ) : null}
      {/* D-F2: the attempts nobody graded. The line appears only when one waits. */}
      {ungraded > 0 ? (
        <p className="muted small tile-note">
          {ungraded === 1
            ? '1 answer is not marked: it could not be read. Nothing was scored for or against you.'
            : `${ungraded} answers are not marked: they could not be read. Nothing was scored for or against you.`}
        </p>
      ) : null}
    </>
  );
}
