import { act, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ApiError, createDemoApi } from '@/api';
import type { RetentionReportResponse } from '@/api/types';
import { toastStore } from '@/app/toast';
import { mount, status, stubApi } from './helpers/dashboard';
import { held } from './helpers/held';

it('shows zero confirmations as a plain line, with no tile, when all practiced work is confirmed', async () => {
  const mastery = { total: 11, practiced: 8, inferred: 3, to_confirm: [] };
  const view = await mount({ api: stubApi({ getStatus: async () => status({ mastery }) }) });
  const fold = view.container.querySelector('.progress-more') as HTMLElement;
  expect(within(fold).getByText(/^Topics to confirm: 0\./)).toBeTruthy();
  expect(within(fold).getByText(/^Practiced: 8\./)).toBeTruthy();
  expect(within(fold).getByText(/^Shown by the starting questions: 3\./)).toBeTruthy();
  // Each figure shows one time, as a line of the list. No boxed tile repeats it.
  expect(view.container.querySelectorAll('.stat')).toHaveLength(0);
  expect(fold.querySelectorAll('li')).toHaveLength(6);
});

it('says the retention read failed and shows the report after the toast retry', async () => {
  const pending = held<RetentionReportResponse>();
  const getRetentionReport = vi.fn<() => Promise<RetentionReportResponse>>()
    .mockRejectedValueOnce(new ApiError(503, 'unavailable', 'Report temporarily unavailable.'))
    .mockReturnValueOnce(pending.promise);
  await mount({ api: stubApi({ getRetentionReport }) });
  await screen.findByText('Your results did not load. Reload the page to try again.');
  // A 503 is a service failure: the toast shows the plain line, not the service message.
  expect(toastStore.getSnapshot()[0].message).toBe('The request did not finish.');
  expect(screen.queryByRole('table')).toBeNull();

  await act(async () => { toastStore.getSnapshot()[0].onAction?.(); });
  await act(async () => { pending.release(await createDemoApi().getRetentionReport()); });
  expect(getRetentionReport).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('table')).toBeTruthy();
  expect(screen.getByRole('rowheader', { name: 'All delays' })).toBeTruthy();
  expect(screen.queryByText('Your results did not load. Reload the page to try again.')).toBeNull();
});
