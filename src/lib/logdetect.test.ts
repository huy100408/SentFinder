import { describe, expect, it } from "vitest";
import { countErrorLines, detectLog, fenceLog, isErrorLine, splitLogBlocks } from "./logdetect";

describe("log detector", () => {
  it.each([
    ["2026-12-04 12:30:44 INFO Starting\n2026-12-04 12:30:45 ERROR Failed", "log"],
    ["WARN queue stalled", "log"],
    ["Traceback (most recent call last):\n  File \"a.py\", line 2\nValueError: bad", "trace"],
    ["Error: failure\n    at foo (file.js:10:2)", "trace"],
    ["Last login: Wed Dec 2\nuser@mac ~ % ls\nApplications", "terminal"],
    ["$ npm run build\n> vite build", "terminal"],
    ["   Compiling anyhow v1.0.0\n    Finished dev profile", "terminal"],
    ["npm ERR! missing script", "terminal"],
    ["{\"status\": 200}", "json"],
    ["const total = 3;", "code"],
    ["\u001b[31mred\u001b[0m", "log"],
  ])("classifies %j as %s", (text, kind) => expect(detectLog(text)?.kind).toBe(kind));
  it.each(["Please check the ERROR from yesterday.", "INFO about Friday's plans", "50% complete", "I spent $5 on this", "Hi @hermes!\nCould you check this?", "Meet at 12:30", "42", "warning: take a jacket", "- One\n- Two"])("does not misclassify %j", (text) => expect(detectLog(text)).toBeNull());
  it("round trips fenced text without ANSI controls or early closing", () => {
    const log = detectLog("\u001b[31mERROR failure\u001b[0m\n```")!;
    expect(splitLogBlocks(`Details:\n${fenceLog(log)}\nThanks!`)).toEqual([
      { text: "Details:\n" }, { block: { ...log, text: "ERROR failure\n```" } }, { text: "Thanks!" },
    ]);
  });
});

describe("error lines", () => {
  it("counts only genuine error markers", () => {
    expect(isErrorLine("build failed: 2 errors")).toBe(true);
    expect(countErrorLines("ok\nERROR boom\nall fine\nfatal: nope")).toBe(2);
    expect(countErrorLines("terror free")).toBe(0);
  });
});
