import { describe, expect, it } from "vitest";
import { extractPartialMention, mentionCandidates, parseMentions } from "./mentions";

describe("parseMentions", () => {
  it("extracts handles case-insensitively and expands @all", () => {
    expect(parseMentions("hi @Hermes and @codex", ["hermes", "codex", "claude"])).toEqual([
      "hermes",
      "codex",
    ]);
    expect(parseMentions("@all please", ["hermes", "codex"])).toEqual(["hermes", "codex"]);
    expect(parseMentions("@hermes @hermes", ["hermes"])).toEqual(["hermes"]);
  });
});

describe("mentionCandidates", () => {
  it("includes builtins and workspace agents", () => {
    const c = mentionCandidates("he", ["hermes", "hexbot"]);
    expect(c).toContain("hermes");
    expect(c).toContain("hexbot");
  });
});

describe("extractPartialMention", () => {
  it("finds trailing @query", () => {
    expect(extractPartialMention("hello @cla", 11)).toEqual({ start: 6, query: "cla" });
    expect(extractPartialMention("hello there", 11)).toBeNull();
  });
});
