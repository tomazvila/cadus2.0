/**
 * A dashboard tab left open asks for a new status: when the page becomes visible, when the
 * window gets focus, every 5 minutes, and when the local day changes. Two events close
 * together give one request. The old card stays on screen until the new reply lands.
 */
import { act, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { StatusResponse } from '@/api/types';
import { REFRESH_DEBOUNCE_MS, REFRESH_INTERVAL_MS } from '@/views/dashboard/useStatusRefresh';
import { mount, status, stubApi } from './helpers/dashboard';
import { held } from './helpers/held';

// Timers are fake here, because the tick of the hook is a minute long. The shared setup
// restores real timers after every test.
beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['Date', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'],
    shouldAdvanceTime: true,
  });
  vi.setSystemTime(new Date('2026-09-15T12:00:00'));
});

afterEach(() => {
  setVisibility('visible');
});

function setVisibility(state: 'visible' | 'hidden'): void {
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: state });
}

const advance = async (ms: number): Promise<void> => {
  await act(async () => { await vi.advanceTimersByTimeAsync(ms); });
};

async function mountCounting() {
  const getStatus = vi.fn<() => Promise<StatusResponse>>(async () => status());
  await mount({ api: stubApi({ getStatus }) });
  await screen.findByRole('heading', { name: /Today/ });
  return getStatus;
}

it('asks once when the page becomes visible and the window gets focus together', async () => {
  const getStatus = await mountCounting();
  expect(getStatus).toHaveBeenCalledTimes(1);
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange'));
    window.dispatchEvent(new Event('focus'));
  });
  await advance(REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
  await advance(REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
});

it('asks for nothing while the page is hidden', async () => {
  const getStatus = await mountCounting();
  setVisibility('hidden');
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange'));
    window.dispatchEvent(new Event('focus'));
  });
  await advance(REFRESH_INTERVAL_MS + 60_000);
  expect(getStatus).toHaveBeenCalledTimes(1);
});

it('asks once when the status is 5 minutes old', async () => {
  const getStatus = await mountCounting();
  await advance(REFRESH_INTERVAL_MS - 60_000);
  expect(getStatus).toHaveBeenCalledTimes(1);
  await advance(60_000 + REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
});

it('asks once when the local day changes', async () => {
  vi.setSystemTime(new Date('2026-09-15T23:58:00'));
  const getStatus = await mountCounting();
  // The status is 3 minutes old, below the 5 minute rule, but the day differs.
  vi.setSystemTime(new Date('2026-09-16T00:01:00'));
  await advance(60_000 + REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
  await advance(60_000 + REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
});

it('keeps the old card on screen while the new reply is on its way', async () => {
  const pending = held<StatusResponse>();
  const getStatus = vi.fn<() => Promise<StatusResponse>>()
    .mockResolvedValueOnce(status())
    .mockReturnValueOnce(pending.promise);
  await mount({ api: stubApi({ getStatus }) });
  await screen.findByRole('heading', { name: /Today/ });
  await act(async () => { window.dispatchEvent(new Event('focus')); });
  await advance(REFRESH_DEBOUNCE_MS + 50);
  expect(getStatus).toHaveBeenCalledTimes(2);
  expect(screen.queryByText('Loading your dashboard…')).toBeNull();
  expect(screen.getByRole('heading', { name: /Today/ })).toBeTruthy();
  await act(async () => { pending.release(status({ due_reviews: 7 })); });
  expect(screen.queryByText('Loading your dashboard…')).toBeNull();
});
