import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

/** How close (px) to the bottom still counts as "following the conversation". */
export const STICK_THRESHOLD = 120;

type Metrics = Pick<HTMLElement, "scrollHeight" | "scrollTop" | "clientHeight">;

/** Pixels between the visible bottom edge and the end of the content. */
export const distanceFromBottom = (el: Metrics) => el.scrollHeight - el.scrollTop - el.clientHeight;
export const isNearBottom = (el: Metrics, threshold = STICK_THRESHOLD) => distanceFromBottom(el) <= threshold;

/** Number of newly arrived items given the previous and next list state. */
export function countArrivals(prevCount: number, prevLast: string | null, count: number, last: string | null) {
  if (count <= prevCount || last === prevLast) return 0;
  return count - prevCount;
}

export interface StickOptions {
  /** Number of items in the list. */
  count: number;
  /** Key of the newest item (so prepended history is not counted as "new"). */
  lastKey: string | null;
  /** Distance from the bottom that still auto-follows. Default 120. */
  threshold?: number;
  /** Glide to new messages (false = jump, e.g. prefers-reduced-motion). */
  smooth?: boolean;
  /** When the newest item was sent by the user, always follow it. */
  forceOnNew?: boolean;
}

function scrollEl(el: HTMLElement, behavior: ScrollBehavior) {
  const top = el.scrollHeight;
  if (typeof el.scrollTo === "function") el.scrollTo({ top, behavior });
  else el.scrollTop = top;
}

/**
 * Smart "stick to bottom" for chat-like scrollers.
 * - First content: jumps to the bottom instantly (no re-animating history).
 * - New items while within `threshold`px of the bottom: glides to them.
 * - New items while scrolled up: leaves the view alone and counts them in `unseen`.
 * - Content growing (images, expanded logs, typing row) keeps following while stuck.
 */
export function useStickToBottom<T extends HTMLElement = HTMLDivElement>({
  count, lastKey, threshold = STICK_THRESHOLD, smooth = true, forceOnNew = false,
}: StickOptions) {
  const ref = useRef<T>(null);
  const stuck = useRef(true);
  const prev = useRef<{ count: number; last: string | null }>({ count: 0, last: null });
  const [atBottom, setAtBottom] = useState(true);
  const [unseen, setUnseen] = useState(0);
  const opts = useRef({ threshold, smooth, forceOnNew });
  opts.current = { threshold, smooth, forceOnNew };

  const setStuck = useCallback((value: boolean) => {
    stuck.current = value;
    setAtBottom(value);
    if (value) setUnseen(0);
  }, []);

  /** Scroll handler: wire to the scroller's onScroll. */
  const onScroll = useCallback(() => {
    const el = ref.current;
    if (el) setStuck(isNearBottom(el, opts.current.threshold));
  }, [setStuck]);

  const scrollToBottom = useCallback((behavior?: ScrollBehavior) => {
    const el = ref.current;
    if (!el) return;
    setStuck(true);
    scrollEl(el, behavior ?? (opts.current.smooth ? "smooth" : "instant"));
  }, [setStuck]);

  /** Stop following (e.g. after jumping to an older message). */
  const detach = useCallback(() => setStuck(false), [setStuck]);

  useLayoutEffect(() => {
    const el = ref.current;
    const before = prev.current;
    prev.current = { count, last: lastKey };
    if (!el) return;
    if (before.count === 0) {
      if (count > 0) { stuck.current = true; scrollEl(el, "instant"); }
      return;
    }
    const arrived = countArrivals(before.count, before.last, count, lastKey);
    if (!arrived) return;
    if (stuck.current || opts.current.forceOnNew) {
      setStuck(true);
      scrollEl(el, opts.current.smooth ? "smooth" : "instant");
    } else setUnseen((n) => n + arrived);
  }, [count, lastKey, setStuck]);

  // Follow late-growing content (image loads, expanded logs) while stuck.
  useEffect(() => {
    const el = ref.current;
    const inner = el?.firstElementChild;
    if (!el || !inner || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      if (stuck.current && distanceFromBottom(el) > 1) scrollEl(el, opts.current.smooth ? "smooth" : "instant");
    });
    ro.observe(inner);
    return () => ro.disconnect();
  }, []);

  return { ref, onScroll, atBottom, unseen, scrollToBottom, detach };
}
