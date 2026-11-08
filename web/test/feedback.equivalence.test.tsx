/** The feedback panel while the background equivalence check runs, and when it lands. */
import { describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { createDemoApi } from '@/api';
import { createLifetime } from '@/hooks/useLifetime';
import { EQUIVALENCE_POLL_MS, Feedback, ProofAwareFeedback, settleEquivalence } from '@/views/session/Feedback';
import { graded, ungraded } from './helpers/session';
import type { ApiClient, EquivalencePoll } from '@/api/types';

// D-L6: the reply of a pending answer is ungraded, with no solution, no remediation and no checker line.
const pendingRes = () => ungraded({
  reason: 'equivalence check pending',
  error_tags: ['sign_error'],
  equivalence: { id: 'e1', status: 'pending' },
});
const text = () => document.querySelector('.feedback')!.textContent!;

describe('pending equivalence check', () => {
  it('paints a neutral panel with none of the failure parts', () => {
    render(<Feedback res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()}>
      <div className="diagnosis">Working out what went wrong…</div>
    </Feedback>);
    expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-pending');
    expect(text()).toContain('Checking your answer…');
    for (const gone of ['Not quite', 'Correct', 'nearly passable', 'points', 'Follow-up', 'lesson_fail', 'Working out', 'fresh problem', 'Next problem', 'Waiting for the check']) {
      expect(text()).not.toContain(gone);
    }
    expect(document.querySelector('.feedback-mark')).toBeNull();
    const btn = screen.getByRole('button', { name: 'Continue →' });
    expect(btn.hasAttribute('disabled')).toBe(false);
    expect(btn.getAttribute('aria-disabled')).toBeNull();
    expect(screen.getByRole('button', { name: 'Stop for now' })).toBeTruthy();
  });

  it('is replaced by the correct panel, with no stale chips, when the check lands', async () => {
    vi.useFakeTimers();
    try {
      const life = createLifetime();
      const api: ApiClient = { ...createDemoApi(), getEquivalence: async (): Promise<EquivalencePoll> =>
        ({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'accepted' } }) };
      render(<ProofAwareFeedback api={api} life={life} res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()}>
        <div className="diagnosis">Working out what went wrong…</div>
      </ProofAwareFeedback>);
      expect(text()).toContain('Checking your answer…');
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS + 10); });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-correct');
      expect(text()).toContain('Correct');
      expect(text()).toContain('Your answer waited for a check. It is now marked correct, and your progress is updated.');
      expect(document.querySelector('.chip-xp')).toBeNull();
      expect(document.querySelector('.chip-quality')).toBeNull();
      for (const gone of ['Checking your answer', 'Mark wrong', 'Not quite', 'points', 'nearly passable', 'lesson_fail', 'Working out', 'Follow-up', 'Try again.']) {
        expect(text()).not.toContain(gone);
      }
    } finally { vi.useRealTimers(); }
  });

  it('is replaced by the usual wrong panel when the check refuses', async () => {
    vi.useFakeTimers();
    try {
      const life = createLifetime();
      const api: ApiClient = { ...createDemoApi(), getEquivalence: async (): Promise<EquivalencePoll> =>
        ({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'refused', reason: 'Not the same value.' } }) };
      render(<ProofAwareFeedback api={api} life={life} res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS + 10); });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-incorrect');
      expect(text()).toContain('Not quite');
      expect(text()).not.toContain('Not the same value');
      expect(text()).not.toContain('Checking your answer');
    } finally { vi.useRealTimers(); }
  });
});

const apiWith = (verdict: EquivalencePoll['verdict']): ApiClient => ({ ...createDemoApi(), getEquivalence: async (): Promise<EquivalencePoll> =>
  ({ id: 'e1', attempt_id: 'a-1', verdict }) });
const landAfterPoll = async (verdict: EquivalencePoll['verdict'], res = pendingRes()) => {
  render(<ProofAwareFeedback api={apiWith(verdict)} life={createLifetime()} res={res} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
  await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS + 10); });
};

describe('equivalence steps and final statuses', () => {
  it('renders the steps in order under the neutral panel', () => {
    const res = pendingRes();
    res.equivalence = { id: 'e1', status: 'pending', steps: [{ text: 'Reading your answer: `3, 4`' }, { text: 'Read as: degree 3, leading coefficient 4' }] };
    render(<Feedback res={res} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
    const items = [...document.querySelectorAll('.equivalence-steps li')].map((li) => li.textContent);
    expect(items).toEqual(['Reading your answer: `3, 4`', 'Read as: degree 3, leading coefficient 4']);
    expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-pending');
  });

  it('shows steps that arrive by poll while the check is still pending', async () => {
    vi.useFakeTimers();
    try {
      await landAfterPoll({ status: 'pending', steps: [{ text: 'Reading your answer' }] });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-pending');
      expect(text()).toContain('Reading your answer');
    } finally { vi.useRealTimers(); }
  });

  it('flips to the correct panel in place with XP, Continue and the shorter form', async () => {
    vi.useFakeTimers();
    try {
      await landAfterPoll({ status: 'accepted', xp: 2, accepted_form: '3, 4' });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-correct');
      expect(text()).toContain('Accepted. Shorter form: `3, 4`.');
      expect(document.querySelector('.chip-xp')!.textContent).toBe('+2 points');
      expect(screen.getByRole('button', { name: 'Continue →' })).toBeTruthy();
      for (const gone of ['Not quite', 'Follow-up', 'lesson_fail', 'Checking']) expect(text()).not.toContain(gone);
    } finally { vi.useRealTimers(); }
  });

  it('never paints a red panel with status accepted, even with a stale reason', async () => {
    vi.useFakeTimers();
    try {
      const res = pendingRes();
      res.equivalence_reason = 'The answer is mathematically correct.';
      await landAfterPoll({ status: 'accepted' }, res);
      expect(document.querySelector('.feedback-incorrect')).toBeNull();
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-correct');
    } finally { vi.useRealTimers(); }
  });

  it('shows the reason in the failure panel when the check refuses', async () => {
    vi.useFakeTimers();
    try {
      await landAfterPoll({ status: 'refused', reason: 'Not the same value.' });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-incorrect');
      expect(text()).not.toContain('Not the same value');
      expect(text()).not.toMatch(/learner|stored key|Checked:/);
      // A red verdict carries no pass-level badge, even if the first pass tiered it so.
      expect(document.querySelector('.chip-quality')).toBeNull();
      expect(text()).not.toContain('nearly passable');
    } finally { vi.useRealTimers(); }
  });

  it('shows the neutral unfinished text and the forward button when the check fails', async () => {
    vi.useFakeTimers();
    try {
      await landAfterPoll({ status: 'failed' });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-pending');
      expect(text()).toContain('The check did not finish. This answer counts as pending, not wrong.');
      expect(text()).not.toContain('Not quite');
      expect(document.querySelector('.feedback-mark')).toBeNull();
      expect(screen.getByRole('button', { name: 'Next problem →' })).toBeTruthy();
    } finally { vi.useRealTimers(); }
  });

  it('polls again after the panel is unmounted and mounted again', async () => {
    vi.useFakeTimers();
    try {
      const getEquivalence = vi.fn(async (): Promise<EquivalencePoll> => ({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'pending' } }));
      const api: ApiClient = { ...createDemoApi(), getEquivalence };
      const mount = () => render(<ProofAwareFeedback api={api} life={createLifetime()} res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
      mount().unmount();
      const before = getEquivalence.mock.calls.length;
      mount();
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS + 10); });
      expect(getEquivalence.mock.calls.length).toBeGreaterThan(before);
    } finally { vi.useRealTimers(); }
  });
});

describe('moving on while the check is pending', () => {
  it('continues at once without a poll round-trip and blocks a second press', async () => {
    vi.useFakeTimers();
    try {
      const getEquivalence = vi.fn(async (): Promise<EquivalencePoll> => ({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'pending' } }));
      const api: ApiClient = { ...createDemoApi(), getEquivalence };
      const onContinue = vi.fn();
      render(<ProofAwareFeedback api={api} life={createLifetime()} res={pendingRes()} hasNext onContinue={onContinue} onEnd={vi.fn()} />);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      const before = getEquivalence.mock.calls.length;
      fireEvent.click(screen.getByRole('button', { name: 'Continue →' }));
      expect(onContinue).toHaveBeenCalledTimes(1);
      const busy = screen.getByRole('button', { name: 'Moving on…' });
      expect(busy.hasAttribute('disabled')).toBe(false);
      fireEvent.click(busy);
      expect(onContinue).toHaveBeenCalledTimes(1);
      expect(text()).not.toContain('Waiting for the check');
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS * 3); });
      expect(getEquivalence.mock.calls.length).toBe(before);
    } finally { vi.useRealTimers(); }
  });

  it('ignores a late accepted result after the learner continued', async () => {
    vi.useFakeTimers();
    try {
      let release: (p: EquivalencePoll) => void = () => undefined;
      const getEquivalence = vi.fn(() => new Promise<EquivalencePoll>((r) => { release = r; }));
      const api: ApiClient = { ...createDemoApi(), getEquivalence };
      render(<ProofAwareFeedback api={api} life={createLifetime()} res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      fireEvent.click(screen.getByRole('button', { name: 'Continue →' }));
      await act(async () => { release({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'accepted' } }); await vi.advanceTimersByTimeAsync(0); });
      expect(document.querySelector('.feedback-correct')).toBeNull();
      expect(text()).not.toContain('Correct');
    } finally { vi.useRealTimers(); }
  });

  it('stops the poll when the learner leaves the screen', async () => {
    vi.useFakeTimers();
    try {
      const getEquivalence = vi.fn(async (): Promise<EquivalencePoll> => ({ id: 'e1', attempt_id: 'a-1', verdict: { status: 'pending' } }));
      const api: ApiClient = { ...createDemoApi(), getEquivalence };
      const view = render(<ProofAwareFeedback api={api} life={createLifetime()} res={pendingRes()} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      view.unmount();
      const before = getEquivalence.mock.calls.length;
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS * 3); });
      expect(getEquivalence.mock.calls.length).toBe(before);
    } finally { vi.useRealTimers(); }
  });

  it('keeps a correct first pass unchanged', () => {
    const onContinue = vi.fn();
    render(<ProofAwareFeedback api={createDemoApi()} life={createLifetime()} res={graded({ correct: true })} hasNext onContinue={onContinue} onEnd={vi.fn()} />);
    expect(text()).not.toContain('Mark wrong');
    fireEvent.click(screen.getByRole('button', { name: 'Next problem →' }));
    expect(onContinue).toHaveBeenCalledTimes(1);
  });
});

describe('follow-up rows', () => {
  it('renders no raw key for a lesson_fail row with no targets', () => {
    render(<Feedback res={graded({ correct: false, remediation: [{ kind: 'lesson_fail', targets: [] }] })} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
    expect(text()).toContain('This lesson comes back next time');
    expect(text()).not.toContain('lesson_fail');
  });
  it('hides a row with no text and no targets, and names the targets of a known kind', () => {
    render(<Feedback res={graded({ correct: false, remediation: [
      { kind: 'mystery', targets: [] }, { kind: 'repeat_fail', targets: ['subtraction'] },
    ] })} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
    expect(document.querySelectorAll('.remediation li')).toHaveLength(1);
    expect(text()).toContain('Practice this skill again: subtraction');
    expect(text()).not.toContain('mystery');
  });
});

describe('a pending answer is not a miss (D-L6)', () => {
  it('shows no solution, no verdict and no follow-up while the check runs', () => {
    const res = pendingRes();
    render(<Feedback res={res} hasNext onContinue={vi.fn()} onEnd={vi.fn()} />);
    expect(document.querySelector('.solution')).toBeNull();
    expect(document.querySelector('.remediation')).toBeNull();
    for (const gone of ['Not quite', 'Solution', 'wrong', 'Read the lesson page', 'sign_error']) {
      expect(text()).not.toContain(gone);
    }
    expect(text()).toContain('Checking your answer…');
    expect(screen.getByRole('button', { name: 'Continue →' })).toBeTruthy();
  });

  it('shows the verdict with the solution and the lesson page button when the check refuses', async () => {
    vi.useFakeTimers();
    try {
      const onSettled = vi.fn();
      const verdict: EquivalencePoll['verdict'] = {
        status: 'refused', reason: 'Not the same value.', solution: 'Add 8 and 5.5 to get 13.5.',
        task_status: 'continue', remediation: [],
        teach_first: { topic: 'addition', kp: 'kp1' },
      };
      render(<ProofAwareFeedback api={apiWith(verdict)} life={createLifetime()} res={pendingRes()} hasNext
        onContinue={vi.fn()} onEnd={vi.fn()} onSettled={onSettled} />);
      await act(async () => { await vi.advanceTimersByTimeAsync(EQUIVALENCE_POLL_MS + 10); });
      expect(document.querySelector('.feedback')!.className).toBe('feedback feedback-incorrect');
      expect(text()).toContain('Not quite');
      expect(text()).toContain('Add 8 and 5.5 to get 13.5.');
      expect(text()).not.toContain('Checking your answer');
      expect(screen.getByRole('button', { name: 'Read the lesson page →' })).toBeTruthy();
      expect(onSettled).toHaveBeenCalledTimes(1);
      const settled = onSettled.mock.calls[0]![0];
      expect(settled.teach_first).toEqual({ topic: 'addition', kp: 'kp1' });
      expect(settled.outcome).toBe('incorrect');
    } finally { vi.useRealTimers(); }
  });

  it('drops the next problem when the miss rules closed the task', () => {
    const settled = settleEquivalence(pendingRes(), {
      id: 'e1', attempt_id: 'a-1',
      verdict: { status: 'refused', reason: 'No.', task_status: 'task_failed', solution: 'S' },
    });
    expect(settled.task_status).toBe('task_failed');
    expect(settled.next).toBeNull();
    expect(settled.solution).toBe('S');
    expect(settled.reason).toBeUndefined();
  });
});
