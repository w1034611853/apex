import { useCallback, useEffect, useRef } from "react";

export const VERSION_CLICK_WINDOW_MS = 3000;
export const VERSION_CLICK_TARGET = 5;
const SINGLE_CLICK_DELAY_MS = 250;

export function trackVersionClick(
  previous: number[],
  now = Date.now(),
): { timestamps: number[]; triggered: boolean } {
  const timestamps = previous
    .filter((timestamp) => now - timestamp <= VERSION_CLICK_WINDOW_MS)
    .concat(now);
  if (timestamps.length < VERSION_CLICK_TARGET)
    return { timestamps, triggered: false };
  return { timestamps: [], triggered: true };
}

export function useVersionGesture(
  onSingleClick: () => void,
  onActivated: () => void,
) {
  const timestamps = useRef<number[]>([]);
  const timer = useRef<number | undefined>(undefined);
  const singleClick = useRef(onSingleClick);
  const activated = useRef(onActivated);
  singleClick.current = onSingleClick;
  activated.current = onActivated;

  useEffect(
    () => () => {
      window.clearTimeout(timer.current);
    },
    [],
  );

  return useCallback(() => {
    const result = trackVersionClick(timestamps.current);
    timestamps.current = result.timestamps;
    window.clearTimeout(timer.current);
    if (result.triggered) {
      activated.current();
      return;
    }
    timer.current = window.setTimeout(
      () => singleClick.current(),
      SINGLE_CLICK_DELAY_MS,
    );
  }, []);
}
