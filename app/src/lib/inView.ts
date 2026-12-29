// Which entries of a page are on screen, once scrolling has settled: only
// their values are read from the car.
import { useCallback, useEffect, useRef, useState } from "react";

// Scrolling past a value is no reason to ask the car for something else.
const SETTLE_MS = 500;

/** Gives the ref for entry `i` and the entries in view. `id` names the
 *  layout: with another one it looks again. */
export function useInView(count: number, id: string): [(i: number) => (el: HTMLElement | null) => void, ReadonlySet<number>] {
  const [seen, setSeen] = useState<ReadonlySet<number>>(new Set());
  const els = useRef<(HTMLElement | null)[]>([]);
  const refs = useRef<((el: HTMLElement | null) => void)[]>([]);
  const refFor = useCallback((i: number) => (refs.current[i] ??= (el) => void (els.current[i] = el)), []);
  useEffect(() => {
    const now = new Set<number>();
    let first = true;
    let timer = 0;
    const watch = new IntersectionObserver((entries) => {
      for (const e of entries) {
        const i = els.current.indexOf(e.target as HTMLElement);
        if (e.isIntersecting) now.add(i);
        else now.delete(i);
      }
      clearTimeout(timer);
      timer = window.setTimeout(() => setSeen(new Set(now)), first ? 0 : SETTLE_MS);
      first = false;
    });
    for (const el of els.current.slice(0, count)) if (el) watch.observe(el);
    return () => {
      clearTimeout(timer);
      watch.disconnect();
    };
  }, [count, id]);
  return [refFor, seen];
}
