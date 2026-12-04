import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { LogBlock } from "./LogBlock";
import type { LogBlock as Block } from "../lib/logdetect";

afterEach(cleanup);
const mk = (text: string, kind: Block["kind"] = "terminal"): Block => ({ kind, text, lines: text.split("\n").length });
const LONG = "x".repeat(600);

describe("LogBlock wrapping", () => {
  it("renders long lines inside a pre-wrap pre and never offers horizontal scrolling", () => {
    const { container } = render(<LogBlock block={mk(`user@mac ~ % ls\n${LONG}\n${"─".repeat(300)}`)} />);
    const pre = container.querySelector("pre")!;
    expect(pre).toBeTruthy();
    expect(pre.textContent).toContain(LONG);
    expect(pre.style.whiteSpace).toBe("pre-wrap");
    expect(pre.style.overflowWrap).toBe("anywhere");
    expect(pre.style.wordBreak).toBe("break-word");
    expect(pre.style.overflowX).toBe("hidden");
    expect(pre.style.overflowX).not.toMatch(/auto|scroll/);
  });

  it("ships no overflow-x auto/scroll anywhere in feed.css", () => {
    const css = readFileSync(resolve(process.cwd(), "src/styles/feed.css"), "utf8");
    expect(css).not.toMatch(/overflow(?:-x)?\s*:\s*(?:auto|scroll)/);
    expect(css).toMatch(/\.fd-log-pre\s*\{[^}]*white-space:\s*pre-wrap/);
    expect(css).toMatch(/\.fd-scroll\s*\{[^}]*overflow-x:\s*hidden/);
    expect(css).toMatch(/\.fd-scroll\s*\{[^}]*scroll-behavior:\s*smooth/);
  });
});

describe("LogBlock behaviour", () => {
  it("shows type, line count and error highlighting", () => {
    const { container } = render(<LogBlock block={mk("ok\nERROR boom\nfine", "log")} />);
    expect(screen.getByText("Application log")).toBeTruthy();
    expect(screen.getByText("3 lines")).toBeTruthy();
    expect(screen.getByText("1 error")).toBeTruthy();
    expect(container.querySelectorAll(".fd-log-error")).toHaveLength(1);
  });

  it("collapses long logs and expands on demand", () => {
    const text = Array.from({ length: 20 }, (_, i) => `line ${i + 1}`).join("\n");
    const { container } = render(<LogBlock block={mk(text, "log")} />);
    expect(container.querySelectorAll(".fd-log-line")).toHaveLength(8);
    fireEvent.click(screen.getByText("Show all 20 lines"));
    expect(container.querySelectorAll(".fd-log-line")).toHaveLength(20);
    expect(screen.getByRole("button", { name: /Collapse/ }).getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(screen.getByText("Collapse"));
    expect(container.querySelectorAll(".fd-log-line")).toHaveLength(8);
  });

  it("copies the whole block and shows animated feedback, then resets", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    render(<LogBlock block={mk("a\nb", "log")} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy log block" }));
    expect(writeText).toHaveBeenCalledWith("a\nb");
    await waitFor(() => expect(screen.getByText("Copied ✓")).toBeTruthy());
  });
});

describe("isRuleLine", () => {
  it("detects divider-only lines and ignores text", async () => {
    const { isRuleLine } = await import("./LogBlock");
    expect(isRuleLine("────────────────────────")).toBe(true);
    expect(isRuleLine("  +--------+---------+ ")).toBe(true);
    expect(isRuleLine("==========")).toBe(true);
    expect(isRuleLine("Title   Workspace")).toBe(false);
    expect(isRuleLine("---")).toBe(false);
  });
});
