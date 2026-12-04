import { useMemo, useRef, useState, type KeyboardEvent } from "react";
import * as api from "../lib/api";
import { extractPartialMention, mentionCandidates } from "../lib/mentions";

export function Composer({
  workspaceId,
  agents,
  quickRouting,
}: {
  workspaceId: string;
  agents: string[];
  quickRouting: boolean;
}) {
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<string[]>([]);
  const [open, setOpen] = useState(false);
  const [idx, setIdx] = useState(0);
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLTextAreaElement>(null);

  const cands = useMemo(() => mentionCandidates(query, agents), [query, agents]);

  function onChange(v: string, caret: number) {
    setText(v);
    const partial = extractPartialMention(v, caret);
    if (partial) {
      setQuery(partial.query);
      setOpen(true);
      setIdx(0);
    } else {
      setOpen(false);
    }
  }

  function applyMention(handle: string) {
    const el = inputRef.current;
    const caret = el?.selectionStart ?? text.length;
    const partial = extractPartialMention(text, caret);
    if (!partial) return;
    const next = text.slice(0, partial.start) + "@" + handle + " " + text.slice(caret);
    setText(next);
    setOpen(false);
  }

  function onKey(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (open && cands.length) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setIdx((i) => (i + 1) % cands.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setIdx((i) => (i - 1 + cands.length) % cands.length);
        return;
      }
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        applyMention(cands[idx]);
        return;
      }
      if (e.key === "Escape") {
        setOpen(false);
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void send();
    }
  }

  async function send() {
    if (!text.trim() && attachments.length === 0) return;
    await api.postMessage(workspaceId, text, attachments);
    setText("");
    setAttachments([]);
  }

  async function attach() {
    const path = await api.pickFile();
    if (!path) return;
    const id = await api.importAttachment(workspaceId, path);
    setAttachments((a) => [...a, id]);
  }

  async function onPaste(e: React.ClipboardEvent) {
    const item = [...e.clipboardData.items].find((i) => i.type.startsWith("image/"));
    if (!item) return;
    e.preventDefault();
    const file = item.getAsFile();
    if (!file) return;
    const buf = await file.arrayBuffer();
    const bytes = new Uint8Array(buf);
    let bin = "";
    bytes.forEach((b) => (bin += String.fromCharCode(b)));
    const b64 = btoa(bin);
    const ext = (file.type.split("/")[1] || "png").replace("jpeg", "jpg");
    const id = await api.saveAttachmentBase64(workspaceId, b64, ext);
    setAttachments((a) => [...a, id]);
  }

  return (
    <div className="relative mx-auto mb-4 w-[min(720px,92%)]">
      {open && cands.length > 0 && (
        <ul
          data-testid="mention-menu"
          className="absolute bottom-full mb-2 w-56 overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--bg-elev)] shadow-lg"
        >
          {cands.map((c, i) => (
            <li key={c}>
              <button
                className={`block w-full px-3 py-2 text-left text-sm ${i === idx ? "bg-[var(--bubble)]" : ""}`}
                onMouseDown={(e) => {
                  e.preventDefault();
                  applyMention(c);
                }}
              >
                @{c}
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-end gap-2 rounded-full border border-[var(--border)] bg-[var(--bg-elev)] px-3 py-2 shadow-lg">
        <button type="button" onClick={attach} className="px-2 text-lg" aria-label="Attach">
          +
        </button>
        <textarea
          ref={inputRef}
          data-testid="composer-input"
          rows={1}
          value={text}
          onChange={(e) => onChange(e.target.value, e.target.selectionStart)}
          onKeyDown={onKey}
          onPaste={onPaste}
          placeholder="Message the crew… @mention"
          className="max-h-32 flex-1 resize-none bg-transparent py-2 outline-none"
        />
        <label className="flex items-center gap-1 text-xs text-[var(--muted)]">
          Quick-Routing
          <input
            type="checkbox"
            checked={quickRouting}
            onChange={() => api.setSecurity(workspaceId, { quickRouting: !quickRouting })}
          />
        </label>
        <button type="button" onClick={() => void send()} className="rounded-full bg-[var(--accent)] px-4 py-2 text-sm text-white">
          Send
        </button>
      </div>
    </div>
  );
}
