import { useEffect, useState } from "react";
import * as api from "../lib/api";
import type { ClipboardPayload } from "../lib/types";

const LAST = "sf.lastWorkspace";

export function QuickDrop() {
  const [clip, setClip] = useState<ClipboardPayload>({ kind: "empty" });
  const [agent, setAgent] = useState("hermes");
  const [prompt, setPrompt] = useState("");
  const workspaceId = localStorage.getItem(LAST) ?? "";

  async function loadClip() {
    try {
      setClip(await api.readClipboard());
    } catch {
      setClip({ kind: "empty" });
    }
  }

  useEffect(() => {
    void loadClip();
    let un: (() => void) | undefined;
    api.listenQuickDrop(() => void loadClip()).then((u) => {
      un = u;
    });
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") void api.hideQuickDrop();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      un?.();
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  async function send() {
    await api.quickDropSend({
      workspaceId,
      agent,
      prompt,
      pngBase64: clip.png_base64,
      text: clip.text,
    });
    await api.hideQuickDrop();
  }

  return (
    <div className="flex h-full flex-col gap-2 p-3">
      <div className="text-xs font-semibold">Quick Drop</div>
      {clip.kind === "image" && clip.png_base64 && (
        <img
          alt="clipboard"
          className="max-h-24 rounded-xl object-contain"
          src={`data:image/png;base64,${clip.png_base64}`}
        />
      )}
      {clip.kind === "text" && <p className="line-clamp-3 text-xs">{clip.text}</p>}
      {clip.kind === "empty" && <p className="text-xs text-[var(--muted)]">Clipboard empty</p>}
      <select value={agent} onChange={(e) => setAgent(e.target.value)} className="rounded-xl border border-[var(--border)] px-2 py-1 text-sm">
        <option value="hermes">@hermes</option>
        <option value="codex">@codex</option>
        <option value="claude">@claude</option>
      </select>
      <input
        autoFocus
        value={prompt}
        onChange={(e) => setPrompt(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") void send();
        }}
        placeholder="Prompt"
        className="rounded-xl border border-[var(--border)] px-2 py-1 text-sm"
      />
    </div>
  );
}
