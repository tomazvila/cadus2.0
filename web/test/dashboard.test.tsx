/**
 * The dashboard (S7).
 *
 * Three claims, and each one is a shape rule the screen keeps in every state:
 *   W-C2  exactly one primary button;
 *   W-C3  an empty plan offers the diagnostic — no dead end;
 *   DEP-3 the JSONL export rides the session cookie and carries no token.
 *
 * The status fixture is the frozen `GET /api/status` contract of the web-service spec
 * (`test/helpers/dashboard.tsx`), so every number below is a literal a reader checks by
 * hand: 12 of 40 XP is 30 percent, and a course progress of 0.18 is 18 percent. This part
 * holds the three claims and the ways out; `dashboard.reads.test.tsx` holds the picker, the
 * reads and the payload shapes.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { axe } from 'vitest-axe';
import { ApiError, api as realApi, createDemoApi } from '@/api';
import { hasScheduledWork } from '@/views/Dashboard';
import { toastStore } from '@/app/toast';
import { AXE_IN_JSDOM } from './axe';
import { downloads, objectUrls } from './setup';
import {
  EMPTY_PLAN, ONE_COURSE, mount, pressInMenu, pressInTheOpen, primaries, status, stubApi,
} from './helpers/dashboard';
import type { StatusResponse } from '@/api/types';

// The demo status carries the fixed finish day 2026-11-04, and the card dashes a day
// in the past, so the clock of these tests stands still on 2026-09-15 (only Date is faked;
// timers keep running for waitFor). The shared setup restores real timers after every
// test, so the freeze is set before each one.
beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date('2026-09-15T12:00:00'));
});

describe('the dashboard', () => {
  it('waits with a labelled block, then paints the status card', async () => {
    let release!: (s: StatusResponse) => void;
    const pending = new Promise<StatusResponse>((r) => { release = r; });
    const view = mount({ api: stubApi({ getStatus: () => pending }) });

    expect(await screen.findByText('Loading your dashboard…')).toBeTruthy();
    await act(async () => { release(status()); });
    await view;

    expect(screen.getByRole('heading', { name: '12 / 40 points today' })).toBeTruthy();
    // The course name shows one time, in the course path, and the percent only in the fold.
    expect(screen.queryByText(/% complete/)).toBeNull();
    expect(screen.queryByText(/points to go/)).toBeNull();
    expect(screen.queryByText('Loading your dashboard…')).toBeNull();
  });

  it('renders the counters of the frozen status contract, and nothing derived', async () => {
    await mount();
    // No boxed number tile is on the dashboard. Each figure is one plain line.
    expect(document.querySelectorAll('.stat')).toHaveLength(0);
    const card = document.querySelector('.status-card')!.textContent ?? '';
    expect(card).toContain('28 more points today keep your streak at 3 days.');
    expect(card).toContain('Finish by: Nov 4');
    expect(card).toContain('Review soon: 1.');
    expect(card).toContain('Course: 18%.');
    // The Today card lists the work, so no tile and no line repeats the counts.
    expect(card).not.toContain('due now');
    expect(card).not.toContain('new topics');
    expect(card).not.toContain('Day streak');
    // 12 of 40 is 30 percent of the daily goal.
    expect(document.querySelector('.ring-label strong')!.textContent).toBe('30%');
  });

  it('names the scheduled work in one line, in the order the core reports it, when no Today card lists it', async () => {
    await mount({ api: stubApi({ getStatus: async () => status({ quiz_due: true, today: null }) }) });
    expect(screen.getByText('Up next: 2 reviews · 4 new lessons · a quiz.')).toBeTruthy();
  });

  it('shows the plan of the day one time: the Today card lists it, and no "Up next" line repeats it', async () => {
    await mount({ api: stubApi({ getStatus: async () => status({ quiz_due: true }) }) });
    expect(screen.getByText('Lesson · Fractions · about 15 minutes')).toBeTruthy();
    expect(screen.queryByText(/Up next/)).toBeNull();
  });

  it('counts a nearly-due review as work, so the plan is not empty', () => {
    expect(hasScheduledWork(status({ ...EMPTY_PLAN, nearly_due: 1 }))).toBe(true);
    expect(hasScheduledWork(status({ ...EMPTY_PLAN, drill_due: true }))).toBe(true);
    expect(hasScheduledWork(status(EMPTY_PLAN))).toBe(false);
  });

  // --- W-C2 ---------------------------------------------------------------
  it('W-C2: exactly one primary button while work is scheduled', async () => {
    await mount();
    expect(primaries().length).toBe(1);
    expect(primaries()[0].textContent).toBe('Continue studying');
  });

  it('W-C2: exactly one primary button on an unplaced account', async () => {
    await mount({ api: stubApi({ getStatus: async () => status({ placed: false }) }) });
    expect(primaries().length).toBe(1);
    expect(primaries()[0].textContent).toBe('Answer the starting questions');
  });

  it('W-C2: exactly one primary button on an empty plan, with a next course', async () => {
    await mount({ api: stubApi({ getStatus: async () => status(EMPTY_PLAN) }) });
    expect(primaries().length).toBe(1);
    expect(primaries()[0].textContent).toBe('Start Proofs');
  });

  it('W-C2: exactly one primary button on an empty plan and the last course', async () => {
    await mount({
      api: stubApi({ getStatus: async () => status({ ...EMPTY_PLAN, courses: ONE_COURSE }) }),
    });
    expect(primaries().length).toBe(1);
    expect(primaries()[0].textContent).toBe('Answer the starting questions again');
  });

  it('W-C2: opening the quiet menu adds no second primary', async () => {
    await mount();
    await userEvent.click(screen.getByText(/^More/));
    expect(screen.getByRole('button', { name: 'Map' })).toBeTruthy();
    expect(primaries().length).toBe(1);
  });

  // --- W-C3 ---------------------------------------------------------------
  it('W-C3: an empty plan offers the diagnostic as the primary action', async () => {
    const view = await mount({
      api: stubApi({ getStatus: async () => status({ ...EMPTY_PLAN, courses: ONE_COURSE }) }),
    });
    expect(screen.getByText('Nothing is due now.')).toBeTruthy();

    // In the open, not inside the quiet disclosure: the learner must not open a menu to
    // find the one thing left to do.
    expect(await pressInTheOpen('Answer the starting questions again', view.onDiagnostic))
      .toEqual({ insideDetails: false, calls: 1 });
  });

  it('names the lesson in the retry wait and offers no Continue studying', async () => {
    const until = new Date(Date.now() + 3 * 3_600_000).toISOString();
    await mount({
      api: stubApi({
        getStatus: async () => status({
          ...EMPTY_PLAN,
          courses: ONE_COURSE,
          frontier_wait: { topic: { id: 'fractions', name: 'Fractions' }, until },
        }),
      }),
    });
    expect(screen.getByText(/^Fractions opens again .*\. A lesson with too many misses waits one day\.$/)).toBeTruthy();
    expect(screen.queryByText('Nothing is due now.')).toBeNull();
    expect(screen.queryByRole('button', { name: /Continue studying/ })).toBeNull();
  });

  it('W-C3: an empty plan with a next course still offers the diagnostic beside it', async () => {
    const view = await mount({ api: stubApi({ getStatus: async () => status(EMPTY_PLAN) }) });
    expect(await pressInTheOpen('Answer the starting questions again', view.onDiagnostic))
      .toEqual({ insideDetails: false, calls: 1 });
  });

  it('W-C3: an unplaced account gets the placement and no other action', async () => {
    const view = await mount({
      api: stubApi({ getStatus: async () => status({ placed: false }) }),
    });
    // One action only. A wall of buttons here asks the learner to plan the placement.
    expect(document.querySelectorAll('.view-dashboard button').length).toBe(1);
    expect(await pressInTheOpen('Answer the starting questions', view.onDiagnostic))
      .toEqual({ insideDetails: false, calls: 1 });
  });

  // --- DEP-3 --------------------------------------------------------------
  it('DEP-3: the export downloads through the cookie, not a token', async () => {
    const getItem = vi.spyOn(Storage.prototype, 'getItem');
    const setItem = vi.spyOn(Storage.prototype, 'setItem');
    const fetchMock = vi.fn<(url: string, init: RequestInit) => Promise<Response>>(
      async () =>
        new Response('{"event":"answered"}\n{"event":"session_end"}\n', {
          status: 200,
          headers: { 'Content-Disposition': 'attachment; filename="cadus-events.jsonl"' },
        }),
    );
    vi.stubGlobal('fetch', fetchMock);

    await mount({ api: stubApi({ downloadExport: realApi.downloadExport }) });
    await pressInMenu('Download all my answers');

    await waitFor(() => expect(downloads.length).toBe(1));
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/export');
    // The whole point: the browser attaches the HttpOnly cookie, and the URL carries no
    // credential of any kind.
    expect(init.credentials).toBe('same-origin');
    expect(init.headers).toBeUndefined();
    expect(url).not.toContain('?');
    expect(url.toLowerCase()).not.toContain('token');
    // The service names the file; the client only falls back.
    expect(downloads[0].download).toBe('cadus-events.jsonl');
    expect(downloads[0].href).toContain(objectUrls[0]);
    // No credential is read from or written to storage.
    expect(getItem).not.toHaveBeenCalled();
    expect(setItem).not.toHaveBeenCalled();
  });

  it('DEP-3: a refused export toasts and writes no file', async () => {
    const failing = async () => {
      throw new ApiError(403, 'forbidden', 'The demo has no answers to download.');
    };
    await mount({ api: stubApi({ downloadExport: failing }) });
    await pressInMenu('Download all my answers');

    await waitFor(() => expect(toastStore.getSnapshot().length).toBe(1));
    expect(toastStore.getSnapshot()[0].message).toBe('The demo has no answers to download.');
    expect(downloads.length).toBe(0);
  });

  // --- the ways out -------------------------------------------------------
  it('starts the session before it leaves the screen', async () => {
    const sessionStart = vi.fn(createDemoApi().sessionStart);
    const view = await mount({ api: stubApi({ sessionStart }) });
    await userEvent.click(screen.getByRole('button', { name: 'Continue studying' }));
    await waitFor(() => expect(view.onSession).toHaveBeenCalledTimes(1));
    expect(sessionStart).toHaveBeenCalledTimes(1);
  });

  it('stays on the dashboard when the session refuses to start', async () => {
    const sessionStart = async () => {
      throw new ApiError(500, 'server_error', 'The service failed.');
    };
    const view = await mount({ api: stubApi({ sessionStart }) });
    await userEvent.click(screen.getByRole('button', { name: 'Continue studying' }));
    await waitFor(() => expect(toastStore.getSnapshot().length).toBe(1));
    // The continuation of the refused start runs a tick after its toast.
    await act(async () => {});
    expect(view.onSession).not.toHaveBeenCalled();
  });

  it('posts one session start for a double click in one tick, never two', async () => {
    // Two `session_start` events for one press are two rows in an append-only log.
    //
    // BOTH CLICKS IN ONE TICK, deliberately. React commits `disabled` one render later, and
    // that render is the window a fast second click lands in. A test that awaits between the
    // two clicks proves only that the attribute works, and it stays green with the guard
    // deleted.
    let resolve!: () => void;
    const gate = new Promise<void>((r) => { resolve = () => r(); });
    const demo = createDemoApi();
    const sessionStart = vi.fn(async () => { await gate; return demo.sessionStart(); });
    await mount({ api: stubApi({ sessionStart }) });

    const cta = screen.getByRole('button', { name: 'Continue studying' });
    await act(async () => {
      cta.click();
      cta.click();
      resolve();
    });

    expect(sessionStart).toHaveBeenCalledTimes(1);
  });

  it('hands the quiz its round task and the round, not a bare id', async () => {
    const demo = createDemoApi();
    const round = await demo.startQuizRound(10, 'course');
    const startQuizRound = vi.fn(async () => round);
    const view = await mount({ api: stubApi({ startQuizRound }) });
    await pressInMenu('Open the quiz');

    await waitFor(() => expect(view.onQuiz).toHaveBeenCalledTimes(1));
    // The whole task: the quiz clock reads `time_budget_secs` of the task.
    expect(view.onQuiz).toHaveBeenCalledWith(round.task, round.round);
    expect(startQuizRound).toHaveBeenCalledWith(10, 'course');
  });

  it('shows the service refusal of a quiz during the retake wait, and goes nowhere', async () => {
    const message = 'You can try another quiz tomorrow at 18:35 UTC. A quiz under 80% waits 24 hours.';
    const startQuizRound = vi.fn(async () => { throw new ApiError(409, 'quiz_retake_wait', message); });
    const view = await mount({ api: stubApi({ startQuizRound }) });
    await pressInMenu('Open the quiz');

    await waitFor(() => expect(toastStore.getSnapshot().length).toBe(1));
    expect(toastStore.getSnapshot()[0].message).toBe(message);
    expect(view.onQuiz).not.toHaveBeenCalled();
  });

  it('enrolls in the next course and re-reads the status', async () => {
    const getStatus = vi.fn(async () => status(EMPTY_PLAN));
    const enroll = vi.fn(createDemoApi().enroll);
    await mount({ api: stubApi({ getStatus, enroll }) });
    const before = getStatus.mock.calls.length;

    await userEvent.click(screen.getByRole('button', { name: 'Start Proofs' }));

    await waitFor(() => expect(getStatus.mock.calls.length).toBeGreaterThan(before));
    expect(enroll).toHaveBeenCalledWith('proofs');
    expect(toastStore.getSnapshot()[0].message)
      .toBe('Enrolled in Proofs. Answer the starting questions to get started.');
  });

  it('offers Try again when the status never arrives, and recovers on it', async () => {
    let attempt = 0;
    const getStatus = async () => {
      attempt += 1;
      if (attempt === 1) throw new ApiError(500, 'server_error', 'The service failed.');
      return status();
    };
    await mount({ api: stubApi({ getStatus }) });

    expect(screen.getByText('Could not load your dashboard. Check your connection, then press Try again.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));

    expect(await screen.findByRole('heading', { name: '12 / 40 points today' })).toBeTruthy();
    expect(screen.queryByText('Could not load your dashboard. Check your connection, then press Try again.')).toBeNull();
  });

  it('keeps the secondaries closed until the learner asks', async () => {
    await mount();
    const more = document.querySelector('details.more-menu') as HTMLDetailsElement;
    expect(more.open).toBe(false);
    // Seventeen buttons: five actions, "Your proofs" (D-PR1) among them; the quiz control
    // (D-QZ1) with three lengths, two scopes and "Continue"; then the five goal presets
    // and "Set goal" (D-XP1). The retention card (D-F11) stands on the main dashboard.
    expect(more.querySelectorAll('button').length).toBe(17);
  });

  it('reports zero axe violations', async () => {
    const view = await mount();
    expect(await axe(view.container, AXE_IN_JSDOM)).toHaveNoViolations();
  });

  it('reports zero axe violations on an unplaced account', async () => {
    const view = await mount({
      api: stubApi({ getStatus: async () => status({ placed: false }) }),
    });
    expect(await axe(view.container, AXE_IN_JSDOM)).toHaveNoViolations();
  });
});
describe('the reading fold of the dashboard (D-RL1)', () => {
  it('shows the closed fold under the course card and keeps one primary button', async () => {
    const reading = [{
      title: 'Free Primer', author: 'A. Writer', access: 'free' as const,
      where: 'https://example.org/primer', note: 'Short pages with examples.',
    }];
    await mount({ api: stubApi({ getStatus: () => Promise.resolve(status({ course: { id: 'foundations', name: 'Foundations', reading } })) }) });
    expect(screen.getByText('Books and texts for this course')).toBeTruthy();
    expect((document.querySelector('.reading-fold') as HTMLDetailsElement).open).toBe(false);
    expect(primaries().length).toBe(1);
  });

  it('shows no fold when the course has no list', async () => {
    await mount();
    expect(document.querySelector('.reading-fold')).toBeNull();
  });
});
