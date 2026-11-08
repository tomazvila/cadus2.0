import { useEffect, useRef } from 'react';

/** The most often the tab asks for a new status while it stays in view. */
export const REFRESH_INTERVAL_MS = 5 * 60 * 1000;

/** The tick that looks for a new calendar day and for an old status. */
const TICK_MS = 60 * 1000;

/** Two events in this window, such as a focus and a visibility change, give one request. */
export const REFRESH_DEBOUNCE_MS = 250;

/** The local calendar day of the browser clock, as `YYYY-M-D`. */
function localDay(at: Date = new Date()): string {
  return `${at.getFullYear()}-${at.getMonth() + 1}-${at.getDate()}`;
}

/**
 * Ask for a new dashboard status while the page stays open.
 *
 * `onRefresh` runs when the page becomes visible, when the window gets focus, and when the
 * status is 5 minutes old while the page is in view. It also runs when the local day of the
 * browser differs from the day of the last request. `requestKey` changes with each request,
 * so the hook knows when the last one started. A hidden page asks for nothing.
 */
export function useStatusRefresh(onRefresh: () => void, requestKey: number): void {
  const refresh = useRef(onRefresh);
  const last = useRef<{ at: number; day: string } | null>(null);

  useEffect(() => {
    refresh.current = onRefresh;
  });
  useEffect(() => {
    last.current = { at: Date.now(), day: localDay() };
  }, [requestKey]);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const visible = (): boolean => document.visibilityState !== 'hidden';
    const request = (): void => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (visible()) refresh.current();
      }, REFRESH_DEBOUNCE_MS);
    };
    const onVisibility = (): void => {
      if (visible()) request();
    };
    const tick = setInterval(() => {
      const from = last.current;
      if (!visible() || !from) return;
      const old = Date.now() - from.at >= REFRESH_INTERVAL_MS;
      if (old || localDay() !== from.day) request();
    }, TICK_MS);
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('focus', request);
    return () => {
      clearTimeout(timer);
      clearInterval(tick);
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('focus', request);
    };
  }, []);
}
