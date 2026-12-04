import { useId, useMemo, useRef, useState, type ClipboardEvent, type KeyboardEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Paperclip, Plus, Terminal, X } from "lucide-react";
import * as api from "../lib/api";
import { extractPartialMention, mentionCandidates, replaceMention } from "../lib/mentions";
import { fenceLog, LOG_LABEL, splitLogBlocks, type LogBlock } from "../lib/logdetect";
import type { Agent, Device, FeedEvent, WorkspaceFile } from "../lib/types";
import { AgentAvatar } from "./AgentAvatar";

export function Composer({ workspaceId, agents, quickRouting, agentDetails = [], devices = [], onSent, onSecurity }: {
  workspaceId: string; agents: string[]; quickRouting: boolean; agentDetails?: Agent[]; devices?: Device[];
  onSent?: (event: FeedEvent) => void; onSecurity?: (workspace: WorkspaceFile) => void;
}) {
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<{ id: string; name: string }[]>([]);
  const [logs, setLogs] = useState<{ id: number; block: LogBlock }[]>([]);
  const [open, setOpen] = useState(false);
  const [idx, setIdx] = useState(0);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const logId = useRef(0);
  const menuId = useId();
  const cands = useMemo(() => mentionCandidates(query, agents).slice(0, 9), [query, agents]);
  const showing = open && cands.length > 0;
  const selected = Math.min(idx, cands.length - 1);
  const canSend = Boolean(text.trim() || attachments.length || logs.length);
  const lines = Math.min(5, Math.max(1, text.split("\n").length));

  function updateMention(v: string, caret: number) {
    const partial = extractPartialMention(v, caret);
    if (partial) { setQuery(partial.query); setIdx(0); }
    setOpen(Boolean(partial));
  }
  function applyMention(handle: string) {
    const el = inputRef.current;
    const next = replaceMention(text, el?.selectionStart ?? text.length, handle);
    if (!next) return;
    setText(next.text); setOpen(false);
    requestAnimationFrame(() => { el?.focus(); el?.setSelectionRange(next.caret, next.caret); });
  }
  function onKey(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing) return;
    if (open && e.key === "Escape") { e.preventDefault(); setOpen(false); return; }
    if (showing) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault(); setIdx((selected + (e.key === "ArrowDown" ? 1 : cands.length - 1)) % cands.length); return;
      }
      if ((e.key === "Enter" && !e.shiftKey) || (e.key === "Tab" && !e.shiftKey)) { e.preventDefault(); applyMention(cands[selected]); return; }
    }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); }
  }
  async function send() {
    if (!canSend || busy) return;
    setError(""); setBusy(true);
    try {
      const body = [text, ...logs.map(({ block }) => fenceLog(block))].filter((s) => s.trim()).join("\n\n");
      const event = await api.postMessage(workspaceId, body, attachments.map((a) => a.id));
      setText(""); setAttachments([]); setLogs([]); setOpen(false); onSent?.(event);
    } catch { setError("Message not sent. Your draft is still here."); }
    finally { setBusy(false); }
  }
  async function attach() {
    try {
      const path = await api.pickFile();
      if (!path) return;
      const id = await api.importAttachment(workspaceId, path);
      setAttachments((a) => [...a, { id, name: path.split(/[\\/]/).at(-1) ?? "Attachment" }]);
    } catch { setError("Could not attach the file."); }
  }
  async function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    const item = Array.from(e.clipboardData.items ?? []).find((i) => i.type.startsWith("image/"));
    const file = item?.getAsFile();
    if (file) {
      e.preventDefault();
      try {
        const src = await new Promise<string>((resolve, reject) => { const reader = new FileReader(); reader.onload = () => resolve(String(reader.result)); reader.onerror = reject; reader.readAsDataURL(file); });
        const ext = (file.type.split("/")[1] || "png").replace("jpeg", "jpg");
        const id = await api.saveAttachmentBase64(workspaceId, src.slice(src.indexOf(",") + 1), ext);
        setAttachments((a) => [...a, { id, name: "Pasted image" }]);
      } catch { setError("Could not attach the pasted image."); }
      return;
    }
    const plain = e.clipboardData.getData("text/plain");
    const parts = splitLogBlocks(plain);
    const detected = parts.flatMap((part) => "block" in part ? [part.block] : []);
    if (!detected.length) return;
    e.preventDefault();
    const staged = detected.map((block) => ({ id: ++logId.current, block }));
    const prose = parts.flatMap((part) => "text" in part ? [part.text] : []).join("").trim();
    if (prose) {
      const el = e.currentTarget;
      const start = el.selectionStart;
      setText(text.slice(0, start) + prose + text.slice(el.selectionEnd));
      requestAnimationFrame(() => el.setSelectionRange(start + prose.length, start + prose.length));
    }
    setLogs((prev) => [...prev, ...staged]);
    setOpen(false);
  }

  return <div className="lf-composer-shell"><div className="lf-composer">
    <AnimatePresence>{showing && <motion.ul id={menuId} role="listbox" aria-label="Mention an agent" data-testid="mention-menu" className="lf-mention-menu"
      style={{ transformOrigin: "bottom left" }} initial={{ opacity: 0, y: 10, scale: 0.94 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: 6, scale: 0.96 }} transition={{ type: "spring", stiffness: 420, damping: 28 }}>
      <li className="lf-label lf-mention-title" role="presentation">Mention an agent</li>
      {cands.map((handle, i) => {
        const agent = agentDetails.find((a) => a.handle.toLowerCase() === handle);
        const device = devices.find((d) => d.id === agent?.device_id);
        const status = device?.connection === "offline" ? "Offline" : agent?.status.replaceAll("_", " ") ?? (handle === "all" ? "Notify all agents" : "Not registered");
        return <li id={`${menuId}-${i}`} key={handle} role="option" aria-selected={i === selected} className="lf-mention-option" onMouseDown={(e) => e.preventDefault()} onMouseEnter={() => setIdx(i)} onClick={() => applyMention(handle)}>
          <AgentAvatar handle={handle} status={device?.connection === "offline" ? undefined : agent?.status} />
          <span className="lf-mention-text"><strong>@{handle}</strong><small>{device?.name ? `${device.name} · ` : ""}{status}</small></span>
        </li>;
      })}
    </motion.ul>}</AnimatePresence>
    <AnimatePresence initial={false}>{logs.map(({ id, block }) => <motion.div layout key={id} className="lf-log-chip" initial={{ opacity: 0, y: 8, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, scale: 0.96 }} transition={{ type: "spring", stiffness: 420, damping: 30 }}>
      <Terminal size={16} /><div><strong>{LOG_LABEL[block.kind]} · {block.lines} {block.lines === 1 ? "line" : "lines"}</strong><code>{block.text.trim().split("\n")[0]}</code></div>
      <button type="button" className="lf-icon-btn" aria-label="Remove log block" onClick={() => setLogs((prev) => prev.filter((v) => v.id !== id))}><X size={14} /></button>
    </motion.div>)}</AnimatePresence>
    {!!attachments.length && <div className="lf-attachments">{attachments.map((a, i) => <button type="button" key={`${a.id}-${i}`} className="lf-chip" onClick={() => setAttachments((prev) => prev.filter((_, n) => n !== i))} aria-label={`Remove ${a.name}`}><Paperclip size={13} />{a.name}<X size={13} /></button>)}</div>}
    {error && <p className="lf-error lf-composer-error" role="alert">{error}</p>}
    <div className={`lf-pill ${lines > 1 ? "lf-pill-multi" : ""}`}>
      <button type="button" className="lf-plus" title="Attach file" aria-label="Attach file" disabled={busy} onClick={attach}><Plus size={18} /></button>
      <textarea ref={inputRef} className="lf-compose-input" data-testid="composer-input" aria-label="Message the crew" aria-autocomplete="list" aria-controls={showing ? menuId : undefined} aria-activedescendant={showing ? `${menuId}-${selected}` : undefined} rows={lines} value={text} disabled={busy}
        onChange={(e) => { setText(e.target.value); updateMention(e.target.value, e.target.selectionStart); }} onClick={(e) => updateMention(e.currentTarget.value, e.currentTarget.selectionStart)} onKeyDown={onKey} onBlur={() => setOpen(false)} onPaste={onPaste}
        placeholder="Message the crew… @mention an agent" />
      <label className="lf-quick"><span>Quick-Routing</span><input type="checkbox" className="lf-check" checked={quickRouting} onChange={async () => {
        try { const next = await api.setSecurity(workspaceId, { quickRouting: !quickRouting }); onSecurity?.(next); }
        catch { setError("Could not update quick routing."); }
      }} /></label>
      <button type="button" className="lf-send" disabled={!canSend || busy} onClick={send}>{busy ? "Sending…" : "Send"}</button>
    </div>
  </div></div>;
}
