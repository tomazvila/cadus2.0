/** The explicit batch reveal hides studied material before independent practice. */
import { act, fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { QuizResults } from '@/views/QuizResults';
import type { ApiClient, QuizResultResponse } from '@/api/types';
import { stubApi, Q } from './helpers/quiz';
import { graded } from './helpers/session';

const result: QuizResultResponse = {
  inconclusive: false, score: 0.5, xp: 5, practice_available: true, practice_pending: false,
  answers: [{ problem_id: 'old', text: 'Original question', given_answer: '9', correct: false, outcome: 'incorrect', solution_sketch: 'Original worked solution' }],
};

it('reveals only on request and hides originals for fresh practice while preserving score', async () => {
  const taskQuizResult = vi.fn<ApiClient['taskQuizResult']>().mockResolvedValueOnce(result)
    .mockResolvedValue({ ...result, practice_pending: true, practice_available: false });
  const api = stubApi({ taskQuizResult,
    taskServe: async () => Q(4, { text: 'Fresh independent question', feedback_practice: true }),
    taskAnswer: async () => graded({ correct: true, next: null }),
  });
  render(<QuizResults api={api} taskId="quiz" onUnauthorized={vi.fn()} />);
  expect(taskQuizResult).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(screen.getByText('Show my results')); });
  expect(screen.getByText('Original worked solution')).toBeTruthy();
  expect(screen.getByText('50% of marked answers right · 5 points')).toBeTruthy();
  await act(async () => { fireEvent.click(screen.getByText('Practice the skills you missed')); });
  expect(screen.queryByText('Original worked solution')).toBeNull();
  await act(async () => { fireEvent.click(screen.getByText('Try a fresh problem')); });
  expect(screen.getByText('Fresh independent question')).toBeTruthy();
  fireEvent.change(screen.getByRole('textbox'), { target: { value: '47' } });
  await act(async () => { fireEvent.click(screen.getByText('Submit')); });
  expect(screen.getByText('Practice done. Your quiz result stays the same.')).toBeTruthy();
});

describe('practice recovery', () => {
  it('resumes without revealing the old solution or arming a quiz clock', () => {
    render(<QuizResults api={stubApi()} taskId="quiz" onUnauthorized={vi.fn()} resumePractice />);
    expect(screen.getByText('Try a fresh problem')).toBeTruthy();
    expect(screen.queryByText('Show my results')).toBeNull();
    expect(document.querySelector('.timer')).toBeNull();
  });
});

describe('the round name', () => {
  const show = async (round: QuizResultResponse['round']) => {
    const taskQuizResult = vi.fn<ApiClient['taskQuizResult']>().mockResolvedValue({ ...result, round });
    render(<QuizResults api={stubApi({ taskQuizResult })} taskId="quiz" onUnauthorized={vi.fn()} />);
    await act(async () => { fireEvent.click(screen.getByText('Show my results')); });
  };

  it('names the count and the course of a round', async () => {
    await show({ n: 10, length: 10, scope: 'course', course_name: 'Foundations' });
    expect(screen.getByText('Your quiz result: 10 questions, Foundations')).toBeTruthy();
  });

  it('names the scope all as all my courses', async () => {
    await show({ n: 5, length: 5, scope: 'all', course_name: null });
    expect(screen.getByText('Your quiz result: 5 questions, all my courses')).toBeTruthy();
  });

  it('keeps the plain heading when the quiz is no round', async () => {
    await show(null);
    expect(screen.getByText('Your quiz result')).toBeTruthy();
  });
});
