import { useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowUp, BookOpen, MessageSquare, Settings2, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import Markdown from "react-markdown";
import * as api from "../lib/api";
import type { Assignment, ChatMessage, LilFinderSummary, LlmSettings } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";
import { AssignmentCards } from "./AssignmentCards";

type Exchange = ChatMessage & { id: string; assignments?: Assignment[]; dispatched?: number };
export type FinderTab = "catchup" | "chat" | "settings";
const SPRING = { type: "spring", stiffness: 380, damping: 32 } as const;

function loadHistory(key: string): Exchange[] {
  try { const data: unknown = JSON.parse(localStorage.getItem(key) ?? "[]"); return Array.isArray(data) ? data.filter((x) => x && (x.role === "assistant" || x.role === "user") && typeof x.content === "string" && typeof x.id === "string") : []; }
  catch { return []; }
}

function TypingDots() {
  return <span className="lf-typing" aria-hidden="true"><i /><i /><i /></span>;
}

export function LilFinderPanel({ workspaceId, onClose, onThinking, notify, initialTab = "catchup" }: {
  workspaceId: string; onClose: () => void; onThinking: (busy: boolean) => void; notify: (text: string) => void;
  /** Tab to show; changing it while the panel is open switches tabs. */
  initialTab?: FinderTab;
}) {
  const storageKey = `sf.finder.chat.${workspaceId}`;
  const [history, setHistory] = useState(() => loadHistory(storageKey));
  const historyRef = useRef(history);
  const [tab, setTab] = useState<FinderTab>(initialTab);
  const [busy, setBusy] = useState<FinderTab | null>(null);
  const [summary, setSummary] = useState<LilFinderSummary | null>(null);
  const [message, setMessage] = useState("");
  const [failure, setFailure] = useState<{ tab: FinderTab; text: string } | null>(null);
  const [settings, setSettings] = useState<LlmSettings | null>(null);
  const chatTail = useRef<HTMLDivElement>(null);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => { setTab(initialTab); }, [initialTab]);
  useEffect(() => { onThinking(busy !== null); return () => onThinking(false); }, [busy, onThinking]);
  useEffect(() => { if (tab === "chat") chatTail.current?.scrollIntoView?.({ block: "nearest", behavior: "smooth" }); }, [history, busy, tab]);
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

  const tabs: { id: FinderTab; label: string; icon: ReactNode }[] = [
    { id: "catchup", label: "Catch up", icon: <BookOpen size={14} /> },
    { id: "chat", label: "Chat", icon: <MessageSquare size={14} /> },
    { id: "settings", label: "Settings", icon: <Settings2 size={14} /> },
  ];

  return <motion.aside className="lf-drawer" aria-label="Lil Finder" initial={{ opacity: 0, x: 64 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 48 }} transition={SPRING}>
    <header className="lf-drawer-head">
      <LilFinderMascot size={40} mood={busy ? "working" : "idle"} />
      <div className="min-w-0 flex-1"><h2>Lil Finder</h2><p>Your workspace assistant</p></div>
      <button type="button" className="lf-icon-btn" aria-label="Close Lil Finder" onClick={onClose}><X size={17} /></button>
    </header>
    <div className="lf-tabs" role="group" aria-label="Lil Finder tools">
      {tabs.map((t) => <button key={t.id} type="button" className="lf-tab" aria-pressed={tab === t.id} onClick={() => setTab(t.id)}>
        {tab === t.id && <motion.span layoutId="lf-tab-pill" className="lf-tab-pill" transition={SPRING} />}
        <span className="lf-tab-label">{t.icon} {t.label}</span>
      </button>)}
    </div>
    <div className="lf-drawer-scroll">
      <AnimatePresence mode="wait" initial={false}><motion.div key={tab} className="lf-drawer-inner" initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }} transition={{ duration: 0.16 }}>
        {tab === "catchup" && <>
          <div className="lf-intro"><LilFinderMascot size={64} mood={busy === "catchup" ? "working" : "idle"} /><div><h3>While you were away</h3><p>Get the important changes since your last catch-up.</p></div></div>
          <button type="button" className="lf-btn lf-btn-primary" disabled={Boolean(busy)} onClick={summarize}><BookOpen size={15} /> {busy === "catchup" ? "Reading the feed…" : "Catch me up"}</button>
          {summary && <motion.div key={summary.text} className="lf-note-card" initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} transition={SPRING}>
            <p className="lf-label">{summary.used_llm ? "Lil Finder summary" : "Workspace digest"}</p>
            <div className="lf-markdown"><Markdown>{summary.text}</Markdown></div>
            {!summary.used_llm && <p className="lf-note">Using the local digest. <button type="button" className="lf-link" onClick={() => setTab("settings")}>Review AI settings</button></p>}
          </motion.div>}
        </>}
        {tab === "chat" && <>
          {!history.length && <div className="lf-empty"><LilFinderMascot size={72} /><div><strong>Ask Lil Finder</strong><p>Ask about recent work, blockers, or who should handle the next step.</p></div></div>}
          {history.map((entry) => <motion.div key={entry.id} className={`lf-turn lf-turn-${entry.role}`} initial={{ opacity: 0, y: 10, scale: 0.97 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={SPRING}>
            <p className="lf-label">{entry.role === "user" ? "You" : "Lil Finder"}</p>
            <div className="lf-bubble">{entry.role === "assistant" ? <div className="lf-markdown"><Markdown>{entry.content}</Markdown></div> : <p className="lf-chat-text">{entry.content}</p>}</div>
            {!!entry.assignments?.length && <AssignmentCards assignments={entry.assignments} dispatched={entry.dispatched} onDispatch={async (items) => {
              const tasks = await api.lilFinderDispatch(workspaceId, items);
              if (!tasks.length) throw new Error("No tasks were created.");
              saveHistory((prev) => prev.map((e) => e.id === entry.id ? { ...e, dispatched: tasks.length } : e));
              if (alive.current) notify(`Sent ${tasks.length} ${tasks.length === 1 ? "assignment" : "assignments"}.`);
            }} />}
          </motion.div>)}
          {busy === "chat" && <motion.div className="lf-turn lf-turn-assistant" role="status" aria-label="Lil Finder is thinking" initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={SPRING}><div className="lf-bubble lf-bubble-typing"><TypingDots /></div></motion.div>}
          {settings && !settings.has_key && <p className="lf-note">Chat needs an API key. <button type="button" className="lf-link" onClick={() => setTab("settings")}>Open settings</button></p>}
          <div ref={chatTail} />
        </>}
        {tab === "settings" && <Settings value={settings} onSaved={(s) => { setSettings(s); notify("AI settings saved."); }} />}
        {failure?.tab === tab && <p className="lf-error" role="alert">{failure.text}</p>}
      </motion.div></AnimatePresence>
    </div>
    {tab === "chat" && <form className="lf-compose" onSubmit={(e) => { e.preventDefault(); void send(); }}>
      <textarea className="lf-input" aria-label="Ask Lil Finder" rows={2} placeholder="Ask Lil Finder…" value={message} onChange={(e) => setMessage(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void send(); } }} />
      <button type="submit" className="lf-send-round" aria-label="Send to Lil Finder" disabled={!message.trim() || Boolean(busy)}><ArrowUp size={17} /></button>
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
  return <form className="lf-form" onSubmit={async (e) => {
    e.preventDefault(); setBusy(true); setError("");
    try { const next = await api.saveLlmSettings(base.trim(), model.trim(), key.trim() || null); setKey(""); onSaved(next); }
    catch { setError("Could not save settings. Verify the base URL and model."); }
    finally { setBusy(false); }
  }}>
    <p className="lf-note">Use an OpenAI-compatible endpoint. {value?.source === "env" && "Environment settings take precedence over saved settings."}</p>
    <label>Base URL<input className="lf-input" type="url" required placeholder="https://tokenharbor.ai/v1" value={base} onChange={(e) => setBase(e.target.value)} /></label>
    <label>Model<input className="lf-input" required placeholder="deepseek-v4.1-flash:free" value={model} onChange={(e) => setModel(e.target.value)} /></label>
    <label>API key <small>{value?.has_key ? "Key is set" : value ? "No key set" : "Key status unavailable"}</small><input className="lf-input" autoComplete="new-password" type="password" value={key} placeholder={value?.has_key ? "Leave blank to keep existing key" : "Enter API key"} onChange={(e) => setKey(e.target.value)} /></label>
    <button type="submit" className="lf-btn lf-btn-primary" disabled={busy}>{busy ? "Saving…" : "Save settings"}</button>
    {error && <p role="alert" className="lf-error">{error}</p>}
  </form>;
}
