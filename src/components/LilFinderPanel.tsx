import { useEffect, useRef, useState } from "react";
import { ArrowUp, BookOpen, MessageSquare, Settings2 } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import Markdown from "react-markdown";
import * as api from "../lib/api";
import type { Assignment, ChatMessage, LilFinderSummary, LlmSettings } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";
import { AssignmentCards } from "./AssignmentCards";
import { EmptyState, SurfaceHeader } from "./Surfaces";

type Exchange = ChatMessage & { id: string; assignments?: Assignment[]; dispatched?: number };
type Tab = "catchup" | "chat" | "settings";
function loadHistory(key: string): Exchange[] {
  try { const data: unknown = JSON.parse(localStorage.getItem(key) ?? "[]"); return Array.isArray(data) ? data.filter((x) => x && (x.role === "assistant" || x.role === "user") && typeof x.content === "string" && typeof x.id === "string") : []; }
  catch { return []; }
}

export function LilFinderPanel({ workspaceId, onClose, onThinking, notify }: { workspaceId: string; onClose: () => void; onThinking: (busy: boolean) => void; notify: (text: string) => void }) {
  const storageKey = `sf.finder.chat.${workspaceId}`;
  const [history, setHistory] = useState(() => loadHistory(storageKey));
  const historyRef = useRef(history);
  const [tab, setTab] = useState<Tab>("catchup");
  const [busy, setBusy] = useState<Tab | null>(null);
  const [summary, setSummary] = useState<LilFinderSummary | null>(null);
  const [message, setMessage] = useState("");
  const [failure, setFailure] = useState<{ tab: Tab; text: string } | null>(null);
  const [settings, setSettings] = useState<LlmSettings | null>(null);
  const chatTail = useRef<HTMLDivElement>(null);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => { onThinking(busy !== null); return () => onThinking(false); }, [busy, onThinking]);
  useEffect(() => { if (tab === "chat") chatTail.current?.scrollIntoView?.({ block: "nearest" }); }, [history, busy, tab]);
  useEffect(() => {
    let ignore = false;
    void api.getLlmSettings().then((s) => { if (!ignore) setSettings(s); }).catch(() => {});
    return () => { ignore = true; };
  }, []);

  function saveHistory(change: (prev: Exchange[]) => Exchange[]) {
    const next = change(historyRef.current).slice(-80);
    historyRef.current = next;
    if (alive.current) setHistory(next);
    try { localStorage.setItem(storageKey, JSON.stringify(next)); } catch { /* Chat still works without local storage. */ }
  }
  async function summarize() {
    setFailure(null); setBusy("catchup");
    try { setSummary(await api.lilFinderSummarize(workspaceId)); }
    catch { setFailure({ tab: "catchup", text: "Could not read the workspace summary. Try again." }); }
    finally { setBusy(null); }
  }
  async function send() {
    const content = message.trim();
    if (!content || busy) return;
    if (settings && !settings.has_key) { setFailure({ tab: "chat", text: "Add an API key in Settings to chat with Lil Finder." }); return; }
    setFailure(null); setBusy("chat"); setMessage("");
    const before = historyRef.current;
    const id = crypto.randomUUID();
    saveHistory((prev) => [...prev, { id, role: "user", content }]);
    try {
      const reply = await api.lilFinderChat(workspaceId, before.map(({ role, content }) => ({ role, content })), content);
      saveHistory((prev) => [...prev, { id: `${id}-reply`, role: "assistant", content: reply.text, assignments: reply.assignments }]);
    } catch {
      saveHistory((prev) => prev.filter((item) => item.id !== id)); setMessage(content);
      setFailure({ tab: "chat", text: "Chat couldn't connect. Check your API key, base URL, and model in Settings, then try again." });
    } finally { setBusy(null); }
  }

  return <motion.aside className="sf-drawer" aria-label="Lil Finder" initial={{ opacity: 0, x: 20 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 14 }}>
    <SurfaceHeader title="Lil Finder" subtitle="Your workspace assistant" onClose={onClose} />
    <div className="sf-panel-tabs" aria-label="Lil Finder tools">
      <button className="sf-btn" aria-pressed={tab === "catchup"} onClick={() => setTab("catchup")}><BookOpen size={14} /> Catch up</button>
      <button className="sf-btn" aria-pressed={tab === "chat"} onClick={() => setTab("chat")}><MessageSquare size={14} /> Chat</button>
      <button className="sf-btn" aria-pressed={tab === "settings"} onClick={() => setTab("settings")}><Settings2 size={14} /> Settings</button>
    </div>
    <div className="sf-drawer-scroll">
    <AnimatePresence mode="wait" initial={false}><motion.div key={tab} className="sf-drawer-inner" initial={{ opacity: 0, y: 5 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}>
      {tab === "catchup" && <>
        <div className="sf-finder-intro"><LilFinderMascot className="h-16 w-16" thinking={busy === "catchup"} /><div><h3>While you were away</h3><p>Get the important changes since your last catch-up.</p></div></div>
        <button className="sf-btn sf-primary" disabled={Boolean(busy)} onClick={summarize}><BookOpen size={15} /> {busy === "catchup" ? "Reading the feed…" : "Catch me up"}</button>
        {summary && <motion.div key={summary.text} className="sf-ai-note" initial={{ opacity: 0, y: 7 }} animate={{ opacity: 1, y: 0 }}>
          <p className="sf-label">{summary.used_llm ? "Lil Finder summary" : "Workspace digest"}</p>
          <div className="sf-markdown"><Markdown>{summary.text}</Markdown></div>
          {!summary.used_llm && <p className="sf-note">Using the local digest. <button className="sf-link" onClick={() => setTab("settings")}>Review AI settings</button></p>}
        </motion.div>}
      </>}
      {tab === "chat" && <>
        {!history.length && <EmptyState icon={<MessageSquare size={17} />} title="Ask Lil Finder" hint="Ask about recent work, blockers, or who should handle the next step." />}
        {history.map((entry) => <motion.div key={entry.id} className={`sf-chat-turn sf-chat-${entry.role}`} initial={{ opacity: 0, y: 5 }} animate={{ opacity: 1, y: 0 }}>
          <p className="sf-label">{entry.role === "user" ? "You" : "Lil Finder"}</p>
          {entry.role === "assistant" ? <div className="sf-markdown"><Markdown>{entry.content}</Markdown></div> : <p className="sf-chat-text">{entry.content}</p>}
          {!!entry.assignments?.length && <AssignmentCards assignments={entry.assignments} dispatched={entry.dispatched} onDispatch={async (items) => {
            const tasks = await api.lilFinderDispatch(workspaceId, items);
            if (!tasks.length) throw new Error("No tasks were created.");
            saveHistory((prev) => prev.map((e) => e.id === entry.id ? { ...e, dispatched: tasks.length } : e));
            if (alive.current) notify(`Sent ${tasks.length} ${tasks.length === 1 ? "assignment" : "assignments"}.`);
          }} />}
        </motion.div>)}
        {busy === "chat" && <div className="sf-working" role="status"><LilFinderMascot className="h-8 w-8" thinking /> Thinking<span className="sf-typing"><i /><i /><i /></span></div>}
        {settings && !settings.has_key && <p className="sf-note">Chat needs an API key. <button className="sf-link" onClick={() => setTab("settings")}>Open settings</button></p>}
        <div ref={chatTail} />
      </>}
      {tab === "settings" && <Settings value={settings} onSaved={(s) => { setSettings(s); notify("AI settings saved."); }} />}
      {failure?.tab === tab && <p className="sf-error" role="alert">{failure.text}</p>}
    </motion.div></AnimatePresence>
    </div>
    {tab === "chat" && <form className="sf-panel-compose" onSubmit={(e) => { e.preventDefault(); void send(); }}>
      <textarea className="sf-input" aria-label="Ask Lil Finder" rows={2} placeholder="Ask Lil Finder…" value={message} onChange={(e) => setMessage(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void send(); } }} />
      <button className="sf-btn sf-primary sf-icon" aria-label="Send to Lil Finder" disabled={!message.trim() || Boolean(busy)}><ArrowUp size={17} /></button>
    </form>}
  </motion.aside>;
}

function Settings({ value, onSaved }: { value: LlmSettings | null; onSaved: (s: LlmSettings) => void }) {
  const [base, setBase] = useState(value?.base_url ?? "");
  const [model, setModel] = useState(value?.model ?? "");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { if (value) { setBase(value.base_url); setModel(value.model); } }, [value]);
  return <form className="sf-setup" onSubmit={async (e) => {
    e.preventDefault(); setBusy(true); setError("");
    try { const next = await api.saveLlmSettings(base.trim(), model.trim(), key.trim() || null); setKey(""); onSaved(next); }
    catch { setError("Could not save settings. Verify the base URL and model."); }
    finally { setBusy(false); }
  }}>
    <p className="sf-note">Use an OpenAI-compatible endpoint. {value?.source === "env" && "Environment settings take precedence over saved settings."}</p>
    <label>Base URL<input className="sf-input" type="url" required placeholder="https://tokenharbor.ai/v1" value={base} onChange={(e) => setBase(e.target.value)} /></label>
    <label>Model<input className="sf-input" required placeholder="deepseek-v4.1-flash:free" value={model} onChange={(e) => setModel(e.target.value)} /></label>
    <label>API key <small>{value?.has_key ? "Key is set" : value ? "No key set" : "Key status unavailable"}</small><input className="sf-input" autoComplete="new-password" type="password" value={key} placeholder={value?.has_key ? "Leave blank to keep existing key" : "Enter API key"} onChange={(e) => setKey(e.target.value)} /></label>
    <button className="sf-btn sf-primary" disabled={busy}>{busy ? "Saving…" : "Save settings"}</button>
    {error && <p role="alert" className="sf-error">{error}</p>}
  </form>;
}
