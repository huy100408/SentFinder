import { expect, it } from "vitest";
import { initialWorkspace, shortcutWorkspace, workspaceUnread } from "./workspaces";

const list = [{ id: "one" }, { id: "two" }];
it("restores a known workspace; otherwise picks the first", () => {
  expect(initialWorkspace(list, "two")).toBe("two");
  expect(initialWorkspace(list, "obsolete")).toBe("one");
  expect(initialWorkspace([], null)).toBeUndefined();
});
it("maps Ctrl/Cmd+1–9 and ignores combinations used elsewhere", () => {
  expect(shortcutWorkspace({ key: "2", metaKey: true }, list)).toBe("two");
  expect(shortcutWorkspace({ key: "1", ctrlKey: true }, list)).toBe("one");
  expect(shortcutWorkspace({ key: "1", ctrlKey: true, altKey: true }, list)).toBeUndefined();
  expect(shortcutWorkspace({ key: "9", ctrlKey: true }, list)).toBeUndefined();
});
it("only marks background feed events and clears the workspace when opened", () => {
  const read = new Set<string>();
  const same = workspaceUnread(read, "one", "one", "feed");
  expect(same).toBe(read);
  const unread = workspaceUnread(same, "one", "two", "feed");
  expect([...unread]).toEqual(["two"]);
  expect([...workspaceUnread(unread, "two", "two", "open")]).toEqual([]);
});
