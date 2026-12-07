import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, MotionConfig, motion, useReducedMotion } from "motion/react";
import {
  Activity as ActivityIcon, ArrowUp, ChartColumn, ChevronDown, CircleCheck, Info, MessageCircle, Moon, Paperclip,
  Plus, ShieldCheck, Sun, Terminal, FileText, Fingerprint,
} from "lucide-react";
import * as api from "../lib/api";
import { applyTheme, loadTheme, toggleTheme, type ThemeName } from "../lib/theme";
import type { ApprovalRequest, FeedEvent, WorkspaceSummary } from "../lib/types";
import { AboutSheet } from "./About";
import { ActionConfirmation } from "./ActionConfirmation";
import { Activity } from "./Activity";
import { JoinForm } from "./JoinForm";
import { Statistics } from "./Statistics";
import { hasCommand, invokeCommand } from "./capabilities";
import { GateReview } from "./GateReview";
import * as gates from "../lib/phoneGates";
import { useMobileWorkspace, type MobileWorkspace } from "./useMobileWorkspace";
import { Empty, Notice, spring } from "./ui";
import "./companion.css";

const TABS = ["Feed", "Activity", "Approvals", "Gates", "Statistics"] as const;
type Tab = (typeof TABS)[number];
const TAB_ICONS: Record<Tab, typeof MessageCircle> = {
  Feed: MessageCircle, Activity: ActivityIcon, Approvals: CircleCheck, Gates: ShieldCheck, Statistics: ChartColumn,
};
const TAB_LABELS: Record<Tab, string> = { Feed: "Feed", Activity: "Activity", Approvals: "Approvals", Gates: "Gates", Statistics: "Stats" };
const GATE_POLL_MS = 5000;

type Joined = MobileWorkspace & { state: NonNullable<MobileWorkspace["state"]> };

/* ---------------- feed ---------------- */

const AVATAR_HUES = [211, 262, 152, 28, 340, 190, 45, 290];
const KNOWN_HUES: Record<string, number> = { claude: 18, codex: 152, hermes: 262, gemini: 211, cursor: 190 };
function avatarColor(name: string) {
  const key = name.replace(/^@/, "").toLowerCase();
  if (key in KNOWN_HUES) return `hsl(${KNOWN_HUES[key]} 68% 52%)`;
  let h = 0;
  for (const ch of key) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return `hsl(${AVATAR_HUES[h % AVATAR_HUES.length]} 68% 52%)`;
}
const initials = (name: string) => name.replace(/^@/, "").slice(0, 2).toUpperCase() || "?";
const dayLabel = (ts: number) => {
  const d = new Date(ts), today = new Date();
  const y = new Date(); y.setDate(today.getDate() - 1);
  if (d.toDateString() === today.toDateString()) return "Today";
  if (d.toDateString() === y.toDateString()) return "Yesterday";
  return d.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
};
const timeLabel = (ts: number) => new Date(ts).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

function Feed({ crew }: { crew: Joined }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const thread = useRef<HTMLUListElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const stick = useRef(true);
  const first = useRef(true);
  const reduce = useReducedMotion();
  const me = crew.state.this_device_id;
  const events = useMemo(() => crew.events.slice(-250), [crew.events]);

  useLayoutEffect(() => {
    const list = thread.current;
    if (!list || !stick.current) return;
    if (first.current || reduce || typeof list.scrollTo !== "function") list.scrollTop = list.scrollHeight;
    else list.scrollTo({ top: list.scrollHeight, behavior: "smooth" });
    first.current = false;
  }, [events, reduce]);

  useLayoutEffect(() => { // grow the composer with its text, like Messages
    const el = input.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 132)}px`;
  }, [text]);

  async function send() {
    if (!text.trim() || busy) return;
    setBusy(true);
    setError("");
    try {
      stick.current = true;
      crew.addEvent(await api.postMessage(crew.state.summary.id, text.trim(), []));
      setText("");
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }

  const rows: ReactNode[] = [];
  let lastDay = "";
  events.forEach((event: FeedEvent, i) => {
    const day = dayLabel(event.ts);
    if (day !== lastDay) { rows.push(<li key={`d-${day}-${event.id}`} className="m-day" aria-hidden="true">{day}</li>); lastDay = day; }
    const prev = events[i - 1], next = events[i + 1];
    const mine = event.device_id === me && event.kind === "message";
    const system = event.kind !== "message" && event.kind !== "image";
    const firstOfRun = !prev || prev.author !== event.author || dayLabel(prev.ts) !== day || event.ts - prev.ts > 5 * 60_000;
    const lastOfRun = !next || next.author !== event.author || event.ts - next.ts < -5 * 60_000;
    rows.push(<motion.li key={event.id} className={`m-msg${mine ? " m-mine" : ""}`}
      initial={first.current ? false : { opacity: 0, y: 14, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }}
      transition={spring}>
      {!mine && <span className={`m-avatar${lastOfRun ? "" : " m-spacer"}`} style={{ background: avatarColor(event.author) }} aria-hidden="true">{initials(event.author)}</span>}
      <div className="m-bubble-col">
        {!mine && firstOfRun && <b className="m-author">{event.author}</b>}
        <div className={`m-bubble${system ? " m-system" : ""}`}>
          {event.text}
          {!!event.attachments.length && <div className="m-attach"><Paperclip size={12} aria-hidden="true" />{event.attachments.length} attachment(s)</div>}
        </div>
        {lastOfRun && <time className="m-msg-time" dateTime={new Date(event.ts).toISOString()}>{timeLabel(event.ts)}</time>}
      </div>
    </motion.li>);
  });

  return <section className="m-feed" aria-label="Crew feed">
    <ul className="m-thread" ref={thread} onScroll={(e) => {
      const list = e.currentTarget;
      stick.current = list.scrollHeight - list.scrollTop - list.clientHeight < 80;
    }}>
      {!events.length && <li><Empty icon={<MessageCircle size={28} />} title="No messages yet"
        text="Messages from your agents and devices appear here as they sync." /></li>}
      {rows}
    </ul>
    <form className="m-compose" onSubmit={(e) => { e.preventDefault(); void send(); }}>
      <textarea ref={input} aria-label="Message" placeholder="Message your crew…" rows={1} value={text} disabled={busy}
        onChange={(e) => setText(e.target.value)} />
      <button className="m-send" aria-label="Send" disabled={busy || !text.trim()}><ArrowUp size={20} strokeWidth={2.6} /></button>
      {error && <p role="alert">{error}</p>}
    </form>
  </section>;
}

/* ---------------- approvals ---------------- */

function kindIcon(kind: string) {
  if (kind.includes("shell") || kind.includes("command")) return <Terminal size={18} />;
  if (kind.includes("file") || kind.includes("write")) return <FileText size={18} />;
  return <ShieldCheck size={18} />;
}

function Approvals({ crew }: { crew: Joined }) {
  const [busy, setBusy] = useState(false);
  const dispatching = useRef(false);
  const [error, setError] = useState("");
  const [decisions, setDecisions] = useState<Record<string, ApprovalRequest>>({});
  const [review, setReview] = useState<{ id: string; trigger: HTMLButtonElement }>();
  const pending = crew.state.approvals.filter((a) => a.status === "pending" && !decisions[a.id]);
  const reviewed = review && pending.some((a) => a.id === review.id) ? review : undefined;
  useEffect(() => { if (review && !reviewed) setReview(undefined); }, [review, reviewed]);

  async function decide(id: string, approve: boolean) {
    if (dispatching.current || !pending.some((a) => a.id === id)) return;
    dispatching.current = true;
    setReview(undefined);
    setBusy(true);
    setError("");
    try {
      const decision = await api.decideApproval(crew.state.summary.id, id, approve);
      setDecisions((prev) => ({ ...prev, [id]: decision }));
      await crew.refresh();
    } catch (e) { setError(String(e)); }
    finally { dispatching.current = false; setBusy(false); }
  }

  return <section className="m-stack" aria-label="Approval requests">
    <h2 className="m-section-title">Pending approvals</h2>
    {error && <Notice bad>{error}</Notice>}
    {!pending.length && <Empty icon={<CircleCheck size={28} />} title="All clear" text="No pending approval requests." />}
    {/* Cards leave instantly (a decided request's Confirm must not linger); the rest re-flow with layout animation. */}
    {pending.map((request) => <motion.article layout className="m-card" key={request.id}
        initial={{ opacity: 0, y: 16 }} animate={{ opacity: 1, y: 0 }} transition={spring}>
        <div className="m-card-head">
          <span className="m-icon-chip m-warn" aria-hidden="true">{kindIcon(request.action.kind)}</span>
          <div>
            <h3>{request.action.description}</h3>
            <p className="m-meta">@{request.requested_by} → @{request.target_agent} · {request.action.kind.replaceAll("_", " ")}</p>
          </div>
        </div>
        {request.action.command && <pre className="m-code">{request.action.command}</pre>}
        {!!request.action.paths.length && <ul className="m-paths">{request.action.paths.map((path, i) => <li key={i}>{path}</li>)}</ul>}
        <div className="m-actions">
          <button className="m-btn m-destructive" disabled={busy || !!reviewed} onClick={() => void decide(request.id, false)}>Deny</button>
          <button className="m-btn m-primary" disabled={busy || (!!reviewed && reviewed.id !== request.id)}
            aria-expanded={reviewed?.id === request.id} onClick={(e) => {
              if (!reviewed && !dispatching.current) setReview({ id: request.id, trigger: e.currentTarget });
            }}>Approve</button>
        </div>
        {/* No exit animation: a stale Confirm must disappear immediately (safety, see ConfirmActions tests). */}
        {reviewed?.id === request.id && <ActionConfirmation title="Approve request?"
          description={`“${request.action.description}” from @${request.requested_by} for @${request.target_agent} in ${crew.state.summary.name}.`}
          confirmLabel="Confirm approval" onCancel={() => { setReview(undefined); reviewed.trigger.focus(); }}
          onConfirm={() => void decide(request.id, true)} />}
      </motion.article>)}
    {Object.values(decisions).map((a) => <Notice key={a.id} ok={a.status === "approved"} bad={a.status !== "approved"}>
      <span role="status">{a.action.description}: {a.status}</span></Notice>)}
  </section>;
}

/* ---------------- gates ---------------- */

/** Foreground-only polling for signed-gate requests addressed to this phone (no push, no background delivery). */
function useGateRequests(workspaceId: string | undefined) {
  const [ids, setIds] = useState<string[]>([]);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!workspaceId) return;
    let live = true;
    const poll = async () => {
      if (document.visibilityState === "hidden") return;
      try {
        if (!(await hasCommand("gate_list"))) return;
        const next = await gates.gateList(workspaceId);
        if (live) setIds(prev => prev.length === next.length && prev.every((v, i) => v === next[i]) ? prev : next);
      } catch { /* transient: keep the last list; nothing is approved by a failed poll */ }
    };
    void poll();
    const timer = setInterval(() => void poll(), GATE_POLL_MS);
    return () => { live = false; clearInterval(timer); setIds([]); };
  }, [workspaceId, tick]);
  return { ids, refresh: () => setTick(t => t + 1) };
}

/** Phone-side: trust the desktop owner only after its fingerprint is typed here and matches natively. */
function TrustOwner({ workspaceId, devices, onTrusted }: { workspaceId: string; devices: { id: string; name: string }[]; onTrusted: () => void }) {
  const [owner, setOwner] = useState("");
  const [typed, setTyped] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function trust() {
    if (busy || !owner || !typed.trim()) return;
    setBusy(true);
    setError("");
    try { await gates.pairingTrustOwner(workspaceId, owner, typed); onTrusted(); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  return <section className="m-card" aria-label="Trust desktop">
    <div className="m-card-head">
      <span className="m-icon-chip" aria-hidden="true"><Fingerprint size={18} /></span>
      <div><h3>Trust your desktop</h3><p className="m-meta">Gate requests are ignored until you do.</p></div>
    </div>
    <p>Pick your desktop and type the fingerprint shown in its <b>Pair phone</b> panel.</p>
    <label className="m-field">Desktop
      <select className="m-input" value={owner} onChange={e => setOwner(e.target.value)}>
        <option value="">Select the desktop…</option>
        {devices.map(d => <option key={d.id} value={d.id}>{d.name}</option>)}
      </select>
    </label>
    <label className="m-field">Fingerprint shown on the desktop
      <input className="m-input m-mono" value={typed} onChange={e => setTyped(e.target.value)} autoComplete="off" autoCapitalize="none" autoCorrect="off" spellCheck={false} />
    </label>
    {error && <Notice bad>{error}</Notice>}
    <div className="m-actions">
      <button type="button" className="m-btn m-primary m-block" disabled={busy || !owner || !typed.trim()} onClick={() => void trust()}>Trust this desktop</button>
    </div>
  </section>;
}

function Gates({ workspaceId, ids, refresh, devices }: { workspaceId: string; ids: string[]; refresh: () => void; devices: { id: string; name: string }[] }) {
  const [view, setView] = useState<gates.GateViewData | null>(null);
  const [error, setError] = useState("");
  const [info, setInfo] = useState<gates.PhonePairingInfo | null>(null);
  const first = ids[0];
  const [infoTick, setInfoTick] = useState(0);
  useEffect(() => { gates.pairingPhoneInfo(workspaceId).then(setInfo, () => setInfo(null)); }, [workspaceId, infoTick]);
  useEffect(() => {
    let live = true;
    setView(null);
    setError("");
    if (first) gates.gateGet(workspaceId, first).then(v => { if (live) setView(v); }, e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [workspaceId, first]);

  return <section className="m-stack" aria-label="Signed gates">
    <h2 className="m-section-title">Gate requests</h2>
    {info && <div className="m-card">
      <div className="m-card-head">
        <span className="m-icon-chip" aria-hidden="true"><ShieldCheck size={18} /></span>
        <div><h3>This phone's fingerprint</h3><p className="m-meta">Enter it on the desktop to pair.</p></div>
      </div>
      <code className="m-fingerprint">{info.fingerprint}</code>
    </div>}
    {info && info.trusted_owner === null && <TrustOwner workspaceId={workspaceId}
      devices={devices.filter(d => d.id !== info.device_id)} onTrusted={() => { setInfoTick(t => t + 1); refresh(); }} />}
    {error && <Notice bad>{error}</Notice>}
    {!first && <Empty icon={<ShieldCheck size={28} />} title="No gate requests" text="Keep this app open to receive signed gate requests from your desktop." />}
    {first && !view && !error && <p className="m-meta" role="status">Loading request…</p>}
    {view && <GateReview key={view.request.id} view={view} targetCurrent={view.target_current}
      materialComplete={view.material_complete} onCancel={() => setView(null)}
      onApprove={async v => { await gates.gateDecide(workspaceId, v.request.id, true); refresh(); }}
      onReject={async v => { await gates.gateDecide(workspaceId, v.request.id, false); refresh(); }} />}
  </section>;
}

/* ---------------- shell ---------------- */

export function Companion() {
  const crew = useMobileWorkspace();
  const { state } = crew;
  const [tab, setTab] = useState<Tab>("Feed");
  const [dir, setDir] = useState(1);
  const [joining, setJoining] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [about, setAbout] = useState(false);
  const [theme, setTheme] = useState<ThemeName>(loadTheme);
  useEffect(() => { applyTheme(theme); }, [theme]);
  useEffect(() => {
    document.documentElement.classList.add("sf-mobile");
    return () => document.documentElement.classList.remove("sf-mobile");
  }, []);
  const joined = state ? { ...crew, state } : undefined;
  const pendingGates = useGateRequests(state?.summary.id);
  const online = state ? state.peers.filter((p) => p.connection !== "offline").length : 0;
  const pendingApprovals = state ? state.approvals.filter((a) => a.status === "pending").length : 0;
  const badges: Partial<Record<Tab, number>> = { Approvals: pendingApprovals, Gates: pendingGates.ids.length };

  function go(next: Tab) {
    if (next === tab) return;
    setDir(TABS.indexOf(next) > TABS.indexOf(tab) ? 1 : -1);
    setTab(next);
  }

  const showJoin = !crew.loading && !switching && (!joined || joining);
  let body: ReactNode;
  if (crew.loading || switching) {
    body = <div className="m-loading"><img src="/lil-finder.png" alt="" />
      <span role="status">{switching ? "Opening workspace…" : "Loading workspaces…"}</span>
      <span className="m-dots" aria-hidden="true"><span /><span /><span /></span></div>;
  } else if (showJoin) {
    body = <div className="m-page m-page-plain">
      <JoinForm cancel={state ? () => setJoining(false) : undefined} join={async (code) => {
        if (!api.isTauri()) throw new Error("Open the native iPhone app to join a workspace.");
        const summary = import.meta.env.VITE_SENTFINDER_IOS === "1" || import.meta.env.TAURI_ENV_PLATFORM === "ios"
          ? await invokeCommand<WorkspaceSummary>("mobile_join", { code })
          : await api.joinWorkspace(code, "");
        await crew.adopt(summary);
        setJoining(false);
        setTab("Feed");
      }} />
    </div>;
  } else if (joined) {
    const page = tab === "Feed" ? <Feed crew={joined} />
      : <div className="m-page">
        {tab === "Activity" && <Activity state={joined.state} />}
        {tab === "Approvals" && <Approvals crew={joined} />}
        {tab === "Gates" && <Gates workspaceId={joined.state.summary.id} ids={pendingGates.ids} refresh={pendingGates.refresh}
          devices={joined.state.workspace.devices} />}
        {tab === "Statistics" && <Statistics workspaceId={joined.state.summary.id} events={crew.events}
          tasks={joined.state.tasks} approvals={joined.state.approvals} />}
      </div>;
    body = <AnimatePresence initial={false} custom={dir} mode="popLayout">
      <motion.div key={`${joined.state.summary.id}-${tab}`} custom={dir} style={{ position: "absolute", inset: 0 }}
        variants={{
          enter: (d: number) => ({ opacity: 0, x: d * 28 }),
          center: { opacity: 1, x: 0 },
          exit: (d: number) => ({ opacity: 0, x: d * -28 }),
        }}
        initial="enter" animate="center" exit="exit" transition={{ duration: 0.24, ease: [0.22, 1, 0.36, 1] }}>
        {page}
      </motion.div>
    </AnimatePresence>;
  }

  return <MotionConfig reducedMotion="user">
    <main className="m-app">
      <div className="m-blobs" aria-hidden="true"><i /><i /><i /></div>
      <header className="m-top">
        <div className="m-top-row">
          <div className="m-brand">
            <img src="/lil-finder.png" alt="" />
            <div>
              <h1>SentFinder</h1>
              <small>{state
                ? <><span className={`m-dot${online ? " m-on" : ""}`} aria-hidden="true" />{online} connected</>
                : "iPhone companion"}</small>
            </div>
          </div>
          <div className="m-top-actions">
            <button className="m-icon-btn" aria-label="Theme" onClick={() => setTheme(toggleTheme(theme))}>
              <AnimatePresence mode="wait" initial={false}>
                <motion.span key={theme} style={{ display: "grid" }} initial={{ rotate: -90, scale: 0.5, opacity: 0 }}
                  animate={{ rotate: 0, scale: 1, opacity: 1 }} exit={{ rotate: 90, scale: 0.5, opacity: 0 }} transition={{ duration: 0.2 }}>
                  {theme === "midnight" ? <Moon size={19} /> : <Sun size={19} />}
                </motion.span>
              </AnimatePresence>
            </button>
            <button className="m-icon-btn" aria-label="About" aria-expanded={about} onClick={() => setAbout(!about)}><Info size={19} /></button>
          </div>
        </div>
        {state && !joining && !crew.loading && <div className="m-ws">
          <label className="m-ws-pill">
            <select aria-label="Workspace" value={state.summary.id} disabled={switching} onChange={(e) => {
              setSwitching(true);
              setTab("Feed");
              void crew.switchTo(e.target.value).finally(() => setSwitching(false));
            }}>
              {crew.workspaces.map((ws) => <option key={ws.id} value={ws.id}>{ws.name}</option>)}
            </select>
            <ChevronDown size={18} aria-hidden="true" />
          </label>
          <button className="m-icon-btn" aria-label="Join another" disabled={switching} onClick={() => setJoining(true)}><Plus size={20} /></button>
        </div>}
        {crew.error && <Notice bad><span role="alert">{crew.error}</span></Notice>}
      </header>

      <div className="m-main">{body}</div>

      {joined && !showJoin && !switching && <nav className="m-tabbar" aria-label="Companion views">
        {TABS.map((name) => {
          const Icon = TAB_ICONS[name];
          const count = badges[name] ?? 0;
          const active = tab === name;
          return <button key={name} className="m-tab" aria-label={name === "Gates" && count ? `Gates (${count})` : name}
            aria-current={active ? "page" : undefined} onClick={() => go(name)}>
            <span className="m-tab-ico">
              {active && <motion.span layoutId="m-tab-pill" className="m-tab-pill" transition={spring} />}
              <Icon size={22} strokeWidth={active ? 2.4 : 2} aria-hidden="true" />
              <AnimatePresence>{count > 0 && <motion.span key={count} className="m-badge" aria-hidden="true"
                initial={{ scale: 0 }} animate={{ scale: 1 }} exit={{ scale: 0 }} transition={{ type: "spring", stiffness: 600, damping: 18 }}>
                {count > 99 ? "99+" : count}</motion.span>}</AnimatePresence>
            </span>
            <span aria-hidden="true">{TAB_LABELS[name]}</span>
          </button>;
        })}
      </nav>}

      <AnimatePresence>{about && <AboutSheet close={() => setAbout(false)} />}</AnimatePresence>
    </main>
  </MotionConfig>;
}