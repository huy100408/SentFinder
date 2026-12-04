import { useEffect, useState } from "react";
import * as api from "../lib/api";
import type { ClipboardPayload } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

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
    <div className="lf-quickdrop">
      <div className="lf-qd-head">
        <LilFinderMascot size={30} />
        <span>Quick Drop</span>
        <small>Esc to close</small>
      </div>
      {clip.kind === "image" && clip.png_base64 && (
        <img alt="clipboard" className="lf-qd-img" src={`data:image/png;base64,${clip.png_base64}`} />
      )}
      {clip.kind === "text" && <p className="lf-qd-text">{clip.text}</p>}
      {clip.kind === "empty" && <p className="lf-qd-empty">Clipboard empty</p>}
      <div className="lf-qd-row">
        <select aria-label="Agent" value={agent} onChange={(e) => setAgent(e.target.value)} className="lf-input">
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
          placeholder="Prompt — Enter to send"
          className="lf-input lf-grow"
        />
      </div>
    </div>
  );
}
