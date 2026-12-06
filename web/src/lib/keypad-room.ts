/**
 * Room for the keypad on a phone.
 *
 * The MathLive keypad is fixed to the bottom edge of the screen. At 390 x 664 px it starts at
 * y = 491, and the Submit button of a problem sat between y = 433 and y = 678: the keypad
 * covered the button on most problems, and a short page had no scroll range to bring the
 * button back. The learner had to close the keypad to send an answer.
 *
 * `keypadRoom` adds the keypad height below the page (`--keypad-room`, read by `body` in
 * `fix-answer.css`). After `SETTLE_MS` it scrolls until the primary button of the card is
 * above the keypad. The scroll stops before the field goes under the sticky top bar. A
 * height of 0 removes the room and stops a scroll that waits: the keypad is closed.
 */

/** The custom property that `body` reads as its bottom padding. */
export const KEYPAD_ROOM = '--keypad-room';

/** The space, in px, between the keypad and the button, and between the top bar and the field. */
const MARGIN = 4;

/**
 * The wait, in ms, between the keypad report and the scroll.
 *
 * A tap sends `pointerup`, then `click` at the same point of the screen. A scroll between
 * the two puts the Submit button under the finger, and the click sends an empty answer
 * (seen in a real engine: "Type an answer, then press Submit." on each tap of the field).
 * The wait puts the scroll after the click.
 */
export const SETTLE_MS = 250;

/** The wait, in ms, between the first scroll and the second pass. */
export const SECOND_PASS_MS = 450;

let pending: number | undefined;

/** Scroll until the primary button of the card is above a keypad of `height` px. */
function lift(field: HTMLElement, height: number): void {
  const button = field.closest('.card')?.querySelector<HTMLElement>('.actions .btn-primary');
  const over = (button ?? field).getBoundingClientRect().bottom - (window.innerHeight - height - MARGIN);
  if (over <= 0) return;
  // A bar that is not sticky scrolls away: its bottom edge is then above the screen.
  const bar = Math.max(document.getElementById('topbar')?.getBoundingClientRect().bottom ?? 0, 0);
  const spare = field.getBoundingClientRect().top - bar - MARGIN;
  const by = Math.min(over, spare);
  if (by > 0) window.scrollBy({ top: by, behavior: 'auto' });
}

export function keypadRoom(field: HTMLElement, height: number): void {
  const root = document.documentElement;
  window.clearTimeout(pending);
  if (height <= 0) {
    root.style.removeProperty(KEYPAD_ROOM);
    delete root.dataset.keypad;
    return;
  }
  root.style.setProperty(KEYPAD_ROOM, `${Math.ceil(height)}px`);
  // `fix-answer.css` reads this on a phone on its side: the symbol keys under the field
  // give way, because the keypad has the same keys and 340 px do not hold both.
  root.dataset.keypad = 'open';
  pending = window.setTimeout(() => {
    lift(field, height);
    // A second pass: a note or a row that appears after the first pass moves the button
    // down again (measured on a 320 px tall screen: 28 px). A button in place does not move.
    pending = window.setTimeout(() => { lift(field, height); }, SECOND_PASS_MS);
  }, SETTLE_MS);
}
