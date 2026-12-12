/**
 * The Today card (D-DP1): the set of the day and one read. The pace of the week is in the
 * "Where your progress comes from" fold.
 *
 * The card reads `status.today` and decides nothing. The set is the plan the service
 * composed, frozen at the first session start of the local day. The card adds no primary
 * action (W-C2): the read button is a plain `.btn`.
 */
import { MathName, plainName } from '@/components/MathName';
import type { StatusResponse, TodayItem } from '@/api/types';

export interface TodayCardProps {
  status: StatusResponse;
  /** Open the page of one topic. */
  onRead: (topicId: string, name: string) => void;
}

const KINDS: Record<string, string> = {
  lesson: 'Lesson',
  review: 'Review',
  drill: 'Speed practice',
  quiz: 'Quiz',
  'multi-step': 'Mixed problem',
};

/** "about 5 minutes" from a budget in seconds, or an empty text when there is none. */
function aboutMinutes(secs: number | null): string {
  if (typeof secs !== 'number' || !(secs > 0)) return '';
  const minutes = Math.ceil(secs / 60);
  return `about ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`;
}

function itemLine(item: TodayItem): string {
  const parts = [
    KINDS[item.task_type] ?? 'Practice',
    item.topic?.name ?? '',
    aboutMinutes(item.time_budget_secs),
  ].filter((part) => part !== '');
  if (item.progress.done) parts.push('Done');
  else if (item.progress.answered > 0) parts.push(`${item.progress.answered} answered`);
  return parts.join(' · ');
}

export function TodayCard({ status, onRead }: TodayCardProps) {
  const today = status.today;
  if (!today) return null;
  const { read } = today;
  const readName = read?.topic.name ?? '';
  return (
    <section className="card today-card">
      <h2>Today</h2>
      {today.set.length === 0 ? (
        <p>Nothing is due today.</p>
      ) : (
        <ul className="today-set">
          {today.set.map((item, i) => (
            <li key={`${item.task_id}-${i}`}><MathName>{itemLine(item)}</MathName></li>
          ))}
        </ul>
      )}
      {read ? (
        <div className="today-read">
          <button type="button" className="btn" onClick={() => { onRead(read.topic.id, plainName(readName)); }}>
            <MathName>{readName ? `Read the lesson text: ${readName}` : 'Read the lesson text'}</MathName>
          </button>
        </div>
      ) : null}
    </section>
  );
}
