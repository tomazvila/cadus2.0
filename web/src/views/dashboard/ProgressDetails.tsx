/** The closed "Where your progress comes from" disclosure of the status card: one line for each figure. */
import { num, pct } from '@/lib/format';
import type { StatusResponse } from '@/api/types';

export function ProgressDetails({ status }: { status: StatusResponse }) {
  const mastery = status.mastery;
  const toConfirm = mastery?.to_confirm?.length ?? 0;
  const week = status.today?.week;
  return (
    <details className="progress-more">
      <summary>Where your progress comes from</summary>
      <ul className="tile-help muted small">
        <li>{`Course: ${pct(status.velocity.course_progress)}%. The share of the course topics you have practiced.`}</li>
        <li>{`Review soon: ${num(status.nearly_due)}. Reviews that come due in the next few days.`}</li>
        {mastery ? (
          <>
            <li>{`Practiced: ${num(mastery.practiced)}. Topics where you answered problems yourself.`}</li>
            <li>{`Shown by the starting questions: ${num(mastery.inferred)}. Topics the starting questions showed you know. One correct answer confirms each one.`}</li>
            <li>{`Topics to confirm: ${toConfirm}. Topics from the starting questions that still need one correct answer.`}</li>
          </>
        ) : null}
        {week ? (
          <li>
            {`This week: ${week.study_days} study ${week.study_days === 1 ? 'day' : 'days'}, ${week.topics_passed} ${week.topics_passed === 1 ? 'topic' : 'topics'} passed.`}
          </li>
        ) : null}
      </ul>
    </details>
  );
}
