/** `keypadRoom`: the Submit button stays above the keypad, the field below the top bar. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { KEYPAD_ROOM, SECOND_PASS_MS, SETTLE_MS, keypadRoom } from '@/lib/keypad-room';

/** A card with a field and a primary button at the given viewport positions. */
function card(fieldTop: number, buttonBottom: number): HTMLElement {
  document.body.innerHTML =
    '<header id="topbar"></header><div class="card"><div id="f"></div>' +
    '<div class="actions"><button class="btn-primary"></button></div></div>';
  const box = (top: number, bottom: number) => ({ top, bottom }) as DOMRect;
  const field = document.getElementById('f') as HTMLElement;
  field.getBoundingClientRect = () => box(fieldTop, fieldTop + 48);
  (document.querySelector('.btn-primary') as HTMLElement).getBoundingClientRect = () => box(buttonBottom - 48, buttonBottom);
  (document.getElementById('topbar') as HTMLElement).getBoundingClientRect = () => box(0, 60);
  return field;
}

describe('keypadRoom', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => {
    vi.useRealTimers();
    document.documentElement.style.removeProperty(KEYPAD_ROOM);
    delete document.documentElement.dataset.keypad;
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  /** jsdom: `innerHeight` is 768. A keypad of 174 px starts at y = 594; the limit is 590. */
  it('scrolls by the part of the button that the keypad covers', () => {
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => undefined);
    keypadRoom(card(400, 640), 174);
    expect(document.documentElement.style.getPropertyValue(KEYPAD_ROOM)).toBe('174px');
    expect(document.documentElement.dataset.keypad).toBe('open');
    // The scroll waits for the click of the tap that opened the keypad.
    expect(scroll).not.toHaveBeenCalled();
    vi.advanceTimersByTime(SETTLE_MS);
    expect(scroll).toHaveBeenCalledWith({ top: 50, behavior: 'auto' });
  });

  it('does a second pass, for a row that appears after the first scroll', () => {
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => undefined);
    keypadRoom(card(400, 640), 174);
    vi.advanceTimersByTime(SETTLE_MS + SECOND_PASS_MS);
    expect(scroll).toHaveBeenCalledTimes(2);
  });

  it('does not scroll when the button is above the keypad', () => {
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => undefined);
    keypadRoom(card(300, 500), 174);
    vi.advanceTimersByTime(SETTLE_MS);
    expect(scroll).not.toHaveBeenCalled();
  });

  it('stops the scroll before the field goes under the top bar', () => {
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => undefined);
    keypadRoom(card(100, 700), 174);
    vi.advanceTimersByTime(SETTLE_MS);
    expect(scroll).toHaveBeenCalledWith({ top: 36, behavior: 'auto' });
  });

  it('removes the room and stops the waiting scroll when the keypad is closed', () => {
    const scroll = vi.spyOn(window, 'scrollBy').mockImplementation(() => undefined);
    const field = card(400, 640);
    keypadRoom(field, 174);
    keypadRoom(field, 0);
    vi.advanceTimersByTime(SETTLE_MS + SECOND_PASS_MS);
    expect(document.documentElement.style.getPropertyValue(KEYPAD_ROOM)).toBe('');
    expect(document.documentElement.dataset.keypad).toBeUndefined();
    expect(scroll).not.toHaveBeenCalled();
  });
});
