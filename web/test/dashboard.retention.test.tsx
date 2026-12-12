/**
 * The retention card of unit f19 (D-F11): the three honesty rules of the screen.
 *
 * The card stands on the main dashboard and loads with it, in the `probes` scope.
 */
import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { mount, stubApi } from './helpers/dashboard';
import type { RetentionReportResponse, RetentionRow } from '@/api/types';

/** One row with the counts a test names, and zeros everywhere else. */
const row = (delay_days: number, over: Partial<RetentionRow> = {}): RetentionRow => ({
  delay_days,
  probes: 0,
  retained_accuracy: null,
  assistance_dependence: null,
  mean_independent_secs: null,
  sufficient: false,
  provenance: {
    independent: 0,
    independent_correct: 0,
    correct: 0,
    assisted: 0,
    repeated: 0,
    unknown_exposure: 0,
    ungraded: 0,
  },
  ...over,
});

/** A report with the rows a test names. */
const report = (rows: RetentionRow[], total = row(0)): RetentionReportResponse => ({
  policy: {
    version: 1,
    label: 'v1 (uncalibrated)',
    calibrated: false,
    digest: 'abcdef0123456789',
    probe_delays_days: [7, 30, 90],
    min_sample: 20,
  },
  retention: { by_delay: rows, total },
  placement: { failed_confirmation: ['fractions'], awaiting_confirmation: ['ratios'] },
  integrated: { served: 3, passed: 1, failed: 1, inconclusive: 0, open: 1, pass_rate: 0.5 },
});

/** Mount the dashboard and answer the report read with `body`. */
async function load(body: RetentionReportResponse) {
  const getRetentionReport = vi.fn(async () => body);
  await mount({ api: stubApi({ getRetentionReport }) });
  await screen.findByRole('table');
  return getRetentionReport;
}

/** The cells of the row whose header reads `label`. */
const cells = (label: string) => {
  const header = screen.getByRole('rowheader', { name: label });
  return Array.from(header.closest('tr')!.querySelectorAll('td')).map((c) => c.textContent ?? '');
};

describe('the retention card', () => {
  it('loads once with the dashboard, inside the quiet menu, in the probes scope', async () => {
    const getRetentionReport = await load(report([row(7)]));
    expect(getRetentionReport).toHaveBeenCalledTimes(1);
    expect(getRetentionReport).toHaveBeenCalledWith('probes');
    expect(screen.queryByRole('button', { name: 'Load the report' })).toBeNull();
    expect(screen.getByRole('table').closest('details')?.className).toBe('more-menu');
  });

  it('marks every delay below the sample size as too few to read yet', async () => {
    await load(report([row(7), row(30), row(90)]));
    expect(cells('30 days later')[0]).toBe('no answer yet · too few to read yet (0 of 20)');
    expect(cells('All delays')[0]).toContain('too few to read yet');
  });

  it('prints "no answer yet" for a delay with no probe, and never a zero', async () => {
    await load(report([row(7), row(30), row(90)]));
    expect(cells('7 days later')[0]).toContain('no answer yet');
    expect(cells('90 days later')[0]).toContain('no answer yet');
    expect(screen.queryByText('0%')).toBeNull();
  });

  it('marks a rate that rests on too few independent answers', async () => {
    await load(
      report([
        row(7, {
          probes: 2,
          retained_accuracy: 1,
          sufficient: false,
          provenance: { ...row(7).provenance, independent: 2, independent_correct: 2 },
        }),
      ]),
    );
    const seven = cells('7 days later');
    expect(seven[0]).toContain('100%');
    expect(seven[0]).toContain('too few to read yet (2 of 20)');
    expect(seven[1]).toBe('2 of 2');
  });

  it('prints the provenance beside the rate it is excluded from', async () => {
    await load(
      report([
        row(7, {
          probes: 4,
          retained_accuracy: 0.5,
          assistance_dependence: 0.25,
          sufficient: true,
          provenance: {
            independent: 2,
            independent_correct: 1,
            correct: 3,
            assisted: 1,
            repeated: 1,
            unknown_exposure: 0,
            ungraded: 0,
          },
        }),
      ]),
    );
    const seven = cells('7 days later');
    expect(seven[0]).toBe('50%');
    expect(seven[1]).toBe('1 of 2');
    expect(seven[2]).toBe('25%');
    expect(seven[3]).toBe('answered with a hint, not counted: 1 · repeated problems, not counted: 1');
  });

  it('names the sample size, the placement error, and the mixed problems, with no line about the measure itself', async () => {
    await load(report([row(7)]));
    expect(screen.queryByText(/not yet checked against long-term results/)).toBeNull();
    expect(screen.getByText('A share shows after 20 answers.')).toBeTruthy();
    expect(screen.getByText(/1 topic missed when asked again/)).toBeTruthy();
    expect(screen.getByText(/3 given, 1 passed/)).toBeTruthy();
    expect(screen.getByText(/share passed 50%/)).toBeTruthy();
    expect(screen.queryByText(/without a decision|still open/)).toBeNull();
  });

  it('leaves out the integrated line when the probes scope answers none', async () => {
    await load({ ...report([row(7)]), integrated: null });
    expect(screen.queryByText(/Integrated tasks/)).toBeNull();
    expect(screen.getByText(/1 topic missed when asked again/)).toBeTruthy();
  });

  it('words the card in plain terms a learner can read', async () => {
    await load(report([row(7)]));
    expect(screen.getByRole('heading', { name: 'What you still remember after some days' })).toBeTruthy();
    expect(screen.getByText('Problems from earlier lessons, asked again after a delay, when they were new to you.')).toBeTruthy();
    expect(screen.getByText('Not counted')).toBeTruthy();
    const text = document.querySelector('.retention-card')!.textContent ?? '';
    for (const word of ['probe', 'digest', 'uncalibrated', 'Provenance', 'never saw']) expect(text).not.toContain(word);
  });
});
