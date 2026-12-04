import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { countArrivals, distanceFromBottom, isNearBottom, STICK_THRESHOLD, useStickToBottom } from "./useStickToBottom";

afterEach(cleanup);

type Metrics = { scrollHeight: number; clientHeight: number; scrollTop: number };
const metrics: Metrics = { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 };
const scrollTo = vi.fn((o: ScrollToOptions) => { metrics.scrollTop = Math.max(0, Number(o.top) - metrics.clientHeight); });

function Harness({ count, lastKey, forceOnNew = false }: { count: number; lastKey: string | null; forceOnNew?: boolean }) {
  const s = useStickToBottom<HTMLDivElement>({ count, lastKey, forceOnNew });
  return <div>
    <div data-testid="scroller" ref={(el) => {
      s.ref.current = el;
      if (!el) return;
      Object.defineProperties(el, {
        scrollHeight: { configurable: true, get: () => metrics.scrollHeight },
        clientHeight: { configurable: true, get: () => metrics.clientHeight },
        scrollTop: { configurable: true, get: () => metrics.scrollTop, set: (v: number) => { metrics.scrollTop = v; } },
        scrollTo: { configurable: true, value: scrollTo },
      });
    }} onScroll={s.onScroll}><div /></div>
    <output data-testid="state">{JSON.stringify({ atBottom: s.atBottom, unseen: s.unseen })}</output>
    <button onClick={() => s.scrollToBottom()}>bottom</button>
    <button onClick={() => s.detach()}>detach</button>
  </div>;
}
const state = () => JSON.parse(screen.getByTestId("state").textContent!);
const scrollUp = (top: number) => { metrics.scrollTop = top; fireEvent.scroll(screen.getByTestId("scroller")); };
function reset() { Object.assign(metrics, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 }); scrollTo.mockClear(); }

describe("scroll helpers", () => {
  it("measures distance and the 120px follow threshold", () => {
    expect(STICK_THRESHOLD).toBe(120);
    expect(distanceFromBottom({ scrollHeight: 1000, clientHeight: 400, scrollTop: 500 })).toBe(100);
    expect(isNearBottom({ scrollHeight: 1000, clientHeight: 400, scrollTop: 480 })).toBe(true);
    expect(isNearBottom({ scrollHeight: 1000, clientHeight: 400, scrollTop: 479 })).toBe(false);
  });
  it("counts arrivals only when the newest item changed", () => {
    expect(countArrivals(2, "a", 3, "b")).toBe(1);
    expect(countArrivals(2, "a", 5, "z")).toBe(3);
    expect(countArrivals(2, "a", 5, "a")).toBe(0);
    expect(countArrivals(5, "a", 3, "a")).toBe(0);
  });
});

describe("useStickToBottom", () => {
  it("jumps instantly to the bottom for the first batch of history", () => {
    reset();
    const { rerender } = render(<Harness count={0} lastKey={null} />);
    expect(scrollTo).not.toHaveBeenCalled();
    rerender(<Harness count={30} lastKey="e30" />);
    expect(scrollTo).toHaveBeenCalledTimes(1);
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: "instant" });
    expect(state()).toEqual({ atBottom: true, unseen: 0 });
  });

  it("glides to a new message when within 120px of the bottom", () => {
    reset();
    const { rerender } = render(<Harness count={3} lastKey="a" />);
    rerender(<Harness count={4} lastKey="b" />); // first content for a non-empty mount is instant
    scrollTo.mockClear();
    scrollUp(500); // 100px from the bottom
    expect(state().atBottom).toBe(true);
    rerender(<Harness count={5} lastKey="c" />);
    expect(scrollTo).toHaveBeenCalledWith({ top: 1000, behavior: "smooth" });
    expect(state().unseen).toBe(0);
  });

  it("stays put and counts unseen messages when scrolled up, then clears on click / at bottom", () => {
    reset();
    const { rerender } = render(<Harness count={3} lastKey="a" />);
    scrollTo.mockClear();
    scrollUp(200); // 400px away
    expect(state().atBottom).toBe(false);
    rerender(<Harness count={4} lastKey="b" />);
    rerender(<Harness count={6} lastKey="d" />);
    expect(scrollTo).not.toHaveBeenCalled();
    expect(state()).toEqual({ atBottom: false, unseen: 3 });
    act(() => { screen.getByText("bottom").click(); });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: "smooth" });
    expect(state()).toEqual({ atBottom: true, unseen: 0 });

    scrollUp(100);
    rerender(<Harness count={7} lastKey="e" />);
    expect(state().unseen).toBe(1);
    scrollUp(590); // user scrolls back down by hand
    expect(state()).toEqual({ atBottom: true, unseen: 0 });
  });

  it("does not count prepended history as new messages", () => {
    reset();
    const { rerender } = render(<Harness count={3} lastKey="c" />);
    scrollUp(100);
    rerender(<Harness count={10} lastKey="c" />);
    expect(state().unseen).toBe(0);
  });

  it("always follows the user's own new message even when scrolled up", () => {
    reset();
    const { rerender } = render(<Harness count={3} lastKey="a" />);
    scrollTo.mockClear();
    scrollUp(100);
    rerender(<Harness count={4} lastKey="mine" forceOnNew />);
    expect(scrollTo).toHaveBeenCalledWith({ top: 1000, behavior: "smooth" });
    expect(state()).toEqual({ atBottom: true, unseen: 0 });
  });

  it("detach() stops following until the user returns to the bottom", () => {
    reset();
    const { rerender } = render(<Harness count={3} lastKey="a" />);
    scrollTo.mockClear();
    act(() => { screen.getByText("detach").click(); });
    rerender(<Harness count={4} lastKey="b" />);
    expect(scrollTo).not.toHaveBeenCalled();
    expect(state().unseen).toBe(1);
  });
});
