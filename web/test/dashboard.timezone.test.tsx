/**
 * The zone of the learner (D-TZ1). The dashboard reports the zone of the browser once, when the
 * status reply names another zone or none. The server then counts every day in it.
 */
import { describe, expect, it, vi } from 'vitest';
import { waitFor } from '@testing-library/react';
import { mount, status, stubApi } from './helpers/dashboard';
import { etaDisplay } from '@/views/Dashboard';
import type { ApiClient } from '@/api/types';

function browserIn(zone: string): void {
  vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
    timeZone: zone,
  } as Intl.ResolvedDateTimeFormatOptions);
}

describe('the report of the zone', () => {
  it('sends the zone of the browser once when the status has none', async () => {
    browserIn('Europe/Vilnius');
    const setTimezone = vi.fn<ApiClient['setTimezone']>(async (timezone) => ({ timezone }));
    const getStatus = vi.fn(async () => status({ timezone: null }));
    await mount({ api: stubApi({ setTimezone, getStatus }) });
    await waitFor(() => expect(setTimezone).toHaveBeenCalledWith('Europe/Vilnius'));
    // The report reloads the card. The reload sends nothing more, even if the stub still says null.
    await waitFor(() => expect(getStatus.mock.calls.length).toBeGreaterThanOrEqual(2));
    expect(setTimezone).toHaveBeenCalledTimes(1);
  });

  it('sends the zone when the status names another zone', async () => {
    browserIn('Europe/Vilnius');
    const setTimezone = vi.fn<ApiClient['setTimezone']>(async (timezone) => ({ timezone }));
    await mount({
      api: stubApi({ setTimezone, getStatus: async () => status({ timezone: 'America/New_York' }) }),
    });
    await waitFor(() => expect(setTimezone).toHaveBeenCalledWith('Europe/Vilnius'));
  });

  it('sends nothing when the status already names the zone of the browser', async () => {
    browserIn('Europe/Vilnius');
    const setTimezone = vi.fn<ApiClient['setTimezone']>(async (timezone) => ({ timezone }));
    await mount({
      api: stubApi({ setTimezone, getStatus: async () => status({ timezone: 'Europe/Vilnius' }) }),
    });
    expect(setTimezone).not.toHaveBeenCalled();
  });

  it('stays quiet when the report fails', async () => {
    browserIn('Europe/Vilnius');
    const setTimezone = vi.fn<ApiClient['setTimezone']>(async () => {
      throw new Error('offline');
    });
    await mount({ api: stubApi({ setTimezone, getStatus: async () => status({ timezone: null }) }) });
    await waitFor(() => expect(setTimezone).toHaveBeenCalledTimes(1));
    expect(document.querySelector('.view-dashboard')).toBeTruthy();
  });
});

describe('the finish day in the reported zone', () => {
  it('counts today in the zone of the status', () => {
    const velocity = { ...status().velocity, eta: '2026-10-12' };
    // 12:00 UTC on 2026-10-12 is still the 12th in UTC, and the 13th in Kiritimati: past.
    const now = new Date('2026-10-12T12:00:00Z');
    expect(etaDisplay(velocity, now, 'UTC')).toBe('2026-10-12');
    expect(etaDisplay(velocity, now, 'Pacific/Kiritimati')).toBe('—');
  });
});
