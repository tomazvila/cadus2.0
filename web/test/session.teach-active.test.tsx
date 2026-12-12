/**
 * Step 5a, active worked examples: the try-first flow and the page without it.
 *
 * The fixtures live in `test/helpers/session.tsx`.
 */
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { act } from 'react';
import { LESSON, P, TEACHING, answerInput, mount, planOf, press, stubApi } from './helpers/session';
import type { ApiClient, TeachCheckResponse, TeachResponse } from '@/api/types';

const PRACTISE = "Start practice";

const STEPS: TeachResponse = {
  ...TEACHING,
  worked_example: { problem: 'Simplify $\\frac{4}{6}$.', steps: ['Both parts divide by 2.', 'So it is $\\frac{2}{3}$.'] },
};

const WITH_TRY: TeachResponse = { ...STEPS, try_first: { problem: 'Is $\\frac{3}{6}$ equal to $\\frac{1}{2}$?' } };

const TRY_REPLY: TeachCheckResponse = {
  part: 'try_first', outcome: 'incorrect', correct: false, answer: 'yes',
  reveal: 'Halving 6 parts gives 3 of them: the same amount, written two ways.',
};

describe('active worked examples', () => {
  it('without active parts the page and its practice button are as before', async () => {
    const taskTeachCheck = vi.fn<ApiClient['taskTeachCheck']>();
    const taskServe = vi.fn<ApiClient['taskServe']>(async () => P(1));
    await mount({ plan: planOf(LESSON), api: stubApi({ taskTeach: async () => STEPS, taskTeachCheck, taskServe }) });

    expect(screen.getByText('Example')).toBeTruthy();
    expect(document.querySelector('.teach-badge')).toBeNull();
    expect(screen.getByText('Both parts divide by 2.')).toBeTruthy();
    expect(screen.queryByLabelText('Answer')).toBeNull();
    await press(PRACTISE);

    expect(taskTeachCheck).not.toHaveBeenCalled();
    expect(taskServe).toHaveBeenCalledTimes(1);
  });

  it('try first: the attempt comes before the example, and the reveal comes with it', async () => {
    const taskTeachCheck = vi.fn<ApiClient['taskTeachCheck']>(async () => TRY_REPLY);
    const taskServe = vi.fn<ApiClient['taskServe']>(async () => P(1));
    await mount({ plan: planOf(LESSON), api: stubApi({ taskTeach: async () => WITH_TRY, taskTeachCheck, taskServe }) });

    // Only the problem: no concept, no example, no practice button.
    expect(screen.getByText('Try this first')).toBeTruthy();
    expect(screen.queryByText(TEACHING.concept)).toBeNull();
    expect(screen.queryByText('Both parts divide by 2.')).toBeNull();
    expect(screen.queryByRole('button', { name: PRACTISE })).toBeNull();

    fireEvent.change(answerInput(), { target: { value: 'no' } });
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Check my attempt' })); });

    expect(taskTeachCheck).toHaveBeenCalledWith('t-lesson', { part: 'try_first', answer: 'no' });
    await waitFor(() => expect(screen.getByText(TRY_REPLY.reveal)).toBeTruthy());
    expect(screen.getByText('Not correct. The answer and the method are below.')).toBeTruthy();
    expect(screen.getByText(TEACHING.concept)).toBeTruthy();
    expect(screen.getByText('Both parts divide by 2.')).toBeTruthy();

    // No practice was served by the attempt; the learner still takes the button.
    expect(taskServe).not.toHaveBeenCalled();
    await press(PRACTISE);
    expect(taskServe).toHaveBeenCalledTimes(1);
  });

  it('a failed check never strands the learner', async () => {
    const taskTeachCheck = vi.fn<ApiClient['taskTeachCheck']>(async () => { throw new Error('down'); });
    await mount({ plan: planOf(LESSON), api: stubApi({ taskTeach: async () => WITH_TRY, taskTeachCheck }) });

    fireEvent.change(answerInput(), { target: { value: 'no' } });
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Check my attempt' })); });

    await waitFor(() => expect(screen.getByText('Your attempt could not be checked. Read on.')).toBeTruthy());
    expect(screen.getByRole('button', { name: PRACTISE })).toBeTruthy();
  });
});
