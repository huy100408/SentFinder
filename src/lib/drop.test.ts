import { afterEach, expect, it, vi } from "vitest";
import { dropTarget, isFileDropNotice, listenNativeDrop, sendClipboard, sendFiles, setDropSettings } from "./drop";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: vi.fn() }));

afterEach(() => {
  vi.clearAllMocks(); vi.unstubAllGlobals(); document.body.replaceChildren();
});

it("hit-tests native physical positions, marks hover, and does not route drops outside targets", async () => {
  const row = document.createElement("li");
  row.dataset.dropAgent = "agent";
  const child = row.appendChild(document.createElement("span"));
  const feed = document.createElement("main");
  feed.classList.add("fd-region");
  document.body.append(row, feed);
  const originalHit = Object.getOwnPropertyDescriptor(document, "elementFromPoint");
  const hit = vi.fn().mockReturnValue(child);
  Object.defineProperty(document, "elementFromPoint", { configurable: true, value: hit });
  vi.stubGlobal("devicePixelRatio", 2);
  const unlisten = vi.fn();
  let nativeHandler!: (e: { payload: DragDropEvent }) => void;
  vi.mocked(getCurrentWebview).mockReturnValue({
    onDragDropEvent: async (callback: typeof nativeHandler) => { nativeHandler = callback; return unlisten; },
  } as ReturnType<typeof getCurrentWebview>);
  const position = { x: 80, y: 60 } as Extract<DragDropEvent, { type: "drop" }>["position"];
  const onDrop = vi.fn();
  try {
    expect(dropTarget(80, 60, 2)).toBe(row);
    const cleanup = await listenNativeDrop(onDrop);
    nativeHandler({ payload: { type: "enter", position, paths: ["a"] } });
    expect(hit).toHaveBeenLastCalledWith(40, 30);
    expect(row.dataset.dropHover).toBe("true");
    nativeHandler({ payload: { type: "drop", position, paths: ["a"] } });
    expect(row.dataset.dropHover).toBeUndefined();
    expect(onDrop).toHaveBeenLastCalledWith({ paths: ["a"], agent: "agent" });
    hit.mockReturnValue(feed);
    nativeHandler({ payload: { type: "drop", position, paths: ["b"] } });
    expect(onDrop).toHaveBeenLastCalledWith({ paths: ["b"], agent: undefined });
    hit.mockReturnValue(document.body);
    nativeHandler({ payload: { type: "drop", position, paths: ["c"] } });
    expect(onDrop).toHaveBeenCalledTimes(2);
    cleanup();
    expect(unlisten).toHaveBeenCalledOnce();
  } finally {
    if (originalHit) Object.defineProperty(document, "elementFromPoint", originalHit);
    else Reflect.deleteProperty(document, "elementFromPoint");
  }
});

it("passes only the destination for clipboard IPC and preserves opt-in and progress flags", async () => {
  const settings = { inbox_dir: "inbox", accept_clipboard: true, accept_files: false, accept_from: ["test-key"] };
  await sendClipboard("ws", "test-key");
  await setDropSettings("ws", settings);
  await sendFiles("ws", "agent", ["/scratch/photo.jpg"], true, "request-id");
  expect(invoke).toHaveBeenNthCalledWith(1, "send_clipboard", { workspaceId: "ws", toDevice: "test-key" });
  expect(invoke).toHaveBeenNthCalledWith(2, "set_drop_settings", { workspaceId: "ws", settings });
  expect(invoke).toHaveBeenNthCalledWith(3, "send_files", { workspaceId: "ws", agent: "agent", paths: ["/scratch/photo.jpg"], confirmed: true, requestId: "request-id" });
});

it("marks addressed drop system notices as non-previewable without affecting older images", () => {
  expect(isFileDropNotice({ kind: "system", text: "📎 File drop for @agent: sample" })).toBe(true);
  expect(isFileDropNotice({ kind: "image", text: "📎 File drop for @agent: sample" })).toBe(false);
});
