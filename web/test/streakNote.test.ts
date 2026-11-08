/**
 * The streak note under the status tiles. A day counts when its points reach the daily goal,
 * so the note names the goal and the points that remain.
 */
import { describe, expect, it } from 'vitest';
import { streakNote } from '@/views/dashboard/MainTiles';

describe('streakNote', () => {
  it('names the goal when a streak runs and no point is earned today', () => {
    expect(streakNote(5, 0, 0, 40))
      .toBe('Reach your daily goal of 40 points today to keep your streak at 5 days.');
    expect(streakNote(1, 0, 0, 40))
      .toBe('Reach your daily goal of 40 points today to keep your streak at 1 day.');
  });

  it('names the points that remain when some points are earned today', () => {
    expect(streakNote(3, 2, 12, 40))
      .toBe('28 more points today keep your streak at 3 days.');
    expect(streakNote(1, 0, 39, 40))
      .toBe('1 more point today keeps your streak at 1 day.');
  });

  it('names the goal when there is no streak and work is due', () => {
    expect(streakNote(0, 4, 0, 40))
      .toBe('Reach your daily goal of 40 points today to start a streak.');
    expect(streakNote(0, 4, 10, 40))
      .toBe('Reach your daily goal of 40 points today to start a streak.');
  });

  it('shows no note when the goal is met or nothing is due', () => {
    expect(streakNote(3, 2, 40, 40)).toBeNull();
    expect(streakNote(3, 2, 55, 40)).toBeNull();
    expect(streakNote(0, 0, 0, 40)).toBeNull();
  });
});
