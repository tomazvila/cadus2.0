import { describe, expect, it } from 'vitest';
import { reportStatusText, taskKindText, taskReasonText } from '@/lib/stageCopy';

describe('stage copy', () => {
  it('names a remediation task in learner words and never shows the kind', () => {
    const why = 'remediation (confirm_failed); peel-back lesson';
    expect(taskKindText('lesson', why)).toBe('Extra practice on a skill you missed');
    const text = taskReasonText(why)!;
    expect(text).toBe('You missed this skill earlier, so the lesson comes again.');
    expect(text).not.toMatch(/confirm_failed|peel-back|remediation/);
  });

  it('names a confirmation task', () => {
    const why = 'confirmation; the course inferred this topic and never tested it';
    expect(taskKindText('review', why)).toBe('Checking a skill the starting questions assumed');
    // The chip says it, so no line repeats it.
    expect(taskReasonText(why)).toBeNull();
  });

  it('maps plain task kinds and selector reasons', () => {
    expect(taskKindText('lesson', 'frontier lesson, 0 in-course dependents, core')).toBe('Lesson');
    expect(taskKindText('drill', null)).toBe('Speed practice');
    expect(taskReasonText('frontier lesson, 0 in-course dependents, core')).toBe('This is the next new skill in your course.');
    expect(taskReasonText('due review; knocks out 2 other due topic(s) via encompassing')).toBeNull();
    expect(taskReasonText('quiz due; 3 questions (1 recent, all-history)')).toBeNull();
    expect(taskReasonText('something new')).toBeNull();
    expect(taskReasonText(null)).toBeNull();
  });

  it('writes the report status without stage ids and without attempt counts', () => {
    expect(reportStatusText('running', 'verification', 1, 3)).toBe('Your report is sent. The result shows here when it is ready.');
    expect(reportStatusText('queued', 'starting', 1, 3)).not.toMatch(/1 of 3/);
    expect(reportStatusText('failed', 'worker_interrupted', 2, 3)).not.toMatch(/worker_interrupted/);
    expect(reportStatusText('completed', 'completed', 1, 3)).toMatch(/finished/);
  });
});
