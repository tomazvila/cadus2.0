/**
 * The one place that turns server routing words into learner words. The plan sends `task_type`
 * and a `why` line that the selector reads back as control state, so the data stays verbatim
 * and only the display passes through here. Operator and diag views show the raw values.
 */

/** The chip of a task: what the learner is about to do. */
export function taskKindText(taskType: string, why: string | null | undefined): string {
  const reason = why ?? '';
  if (reason.startsWith('remediation (')) return 'Extra practice on a skill you missed';
  if (reason.startsWith('confirmation;')) return 'Checking a skill the starting questions assumed';
  switch (taskType) {
    case 'lesson': return 'Lesson';
    case 'review': return 'Review';
    case 'quiz': return 'Quiz';
    case 'drill': return 'Speed practice';
    case 'multi-step': return 'Mixed problem';
    default: return 'Practice';
  }
}

/**
 * The one-line reason under the header. It is null when the server line has no learner
 * meaning, and when the line says only what the chip of the task says.
 */
export function taskReasonText(why: string | null | undefined): string | null {
  const reason = why ?? '';
  if (reason.startsWith('remediation (')) {
    if (reason.includes('one prerequisite question')) return 'This lesson needs this skill. You get one question on it. Then the lesson goes on.';
    if (reason.includes('peel-back lesson')) return 'You missed this skill earlier, so the lesson comes again.';
    if (reason.includes('remedial review')) return 'You missed this skill earlier, so these questions check it again.';
    return null;
  }
  if (reason.startsWith('gap-fill lesson')) return 'This is a skill you need before the course goes on.';
  if (reason.startsWith('frontier lesson')) return 'This is the next new skill in your course.';
  return null;
}

/** The line of a report that has no result yet. */
const REPORT_SENT = 'Your report is sent. The result shows here when it is ready.';

/** What a finished report says, in words that name the outcome. */
const OUTCOME_TEXT: Record<string, string> = {
  regraded: 'Checked: your answer was right, the grade changed.',
  no_issue_found: 'Checked: the key was right.',
  confirmed_issue: 'Checked: the key was wrong, the answer is corrected.',
  needs_review: 'Checked: no decision; the owner reads it.',
  failed: 'The review did not finish. Send the report again later.',
  question_kept: 'Checked: the owner kept the question; it can come back to you.',
  question_retired: 'Checked: the owner removed the question; nobody gets it again.',
};

/** The line after a learner flags a question. It states what happened. */
export const FLAG_SENT = 'Sent. The question is set aside for you until the owner decides.';

/** The line of the report list: the status in plain words. */
export function reportListText(status: string, outcome: string | null, hidden = false): string {
  if (status === 'waiting_owner') return 'Waiting for the owner. The question is set aside for you.';
  if (status === 'queued' || status === 'running') return REPORT_SENT;
  if (hidden) return 'Checked: the details show after the quiz or the starting questions end.';
  const key = status === 'unresolved' ? 'needs_review' : status === 'failed' ? 'failed' : outcome;
  return (key ? OUTCOME_TEXT[key] : undefined) ?? 'The review is finished.';
}

/**
 * The status line of a problem report.
 *
 * The stage and the two attempt counts are fields of the review run. They stay in the
 * signature for the callers and never show.
 */
export function reportStatusText(
  status: string, _stage: string, _attempt: number, _maxAttempts: number, resolution?: string,
): string {
  switch (status) {
    case 'waiting_owner': return FLAG_SENT;
    case 'queued':
    case 'running': return REPORT_SENT;
    case 'completed': return (resolution ? OUTCOME_TEXT[resolution] : undefined) ?? 'The review is finished.';
    case 'unresolved': return OUTCOME_TEXT['needs_review']!;
    default: return OUTCOME_TEXT['failed']!;
  }
}
