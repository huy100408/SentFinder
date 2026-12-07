import { useEffect, useRef, useState } from "react";
import * as api from "../lib/api";
import { applyTheme, loadTheme, toggleTheme, type ThemeName } from "../lib/theme";
import type { ApprovalRequest, WorkspaceSummary } from "../lib/types";
import { About } from "./About";
import { ActionConfirmation } from "./ActionConfirmation";
import { Activity } from "./Activity";
import { JoinForm } from "./JoinForm";
import { Statistics } from "./Statistics";
import { hasCommand, invokeCommand } from "./capabilities";
import { GateReview } from "./GateReview";
import * as gates from "../lib/phoneGates";
import { useMobileWorkspace, type MobileWorkspace } from "./useMobileWorkspace";
import "./companion.css";

const TABS = ["Feed", "Activity", "Approvals", "Gates", "Statistics"] as const;
const GATE_POLL_MS = 5000;

type Joined = MobileWorkspace & { state: NonNullable<MobileWorkspace["state"]> };

function Feed({ crew }: { crew: Joined }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const end = useRef<HTMLLIElement>(null);
  const stick = useRef(true);
  useEffect(() => { if (stick.current) end.current?.scrollIntoView({ block: "nearest" }); }, [crew.events]);

  return <section className="sf-phone-feed" aria-label="Crew feed">
    <ul className="sf-phone-messages" onScroll={(e) => {
      const list = e.currentTarget;
      stick.current = list.scrollHeight - list.scrollTop - list.clientHeight < 80;
    }}>
      {!crew.events.length && <li>No messages synced yet.</li>}
      {crew.events.slice(-250).map((event) => <li key={event.id} className="sf-phone-card">
        <div className="sf-phone-message-meta"><b>{event.author}</b><time dateTime={new Date(event.ts).toISOString()}>
          {new Date(event.ts).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}
        </time></div>
        <div>{event.text}</div>
        {!!event.attachments.length && <small>{event.attachments.length} attachment(s)</small>}
      </li>)}
      <li ref={end} aria-hidden="true" />
    </ul>
    <form className="sf-phone-compose" onSubmit={async (e) => {
      e.preventDefault();
      if (!text.trim() || busy) return;
      setBusy(true);
      setError("");
      try {
        stick.current = true;
        crew.addEvent(await api.postMessage(crew.state.summary.id, text.trim(), []));
        setText("");
      } catch (e) { setError(String(e)); }
      finally { setBusy(false); }
    }}>
      <textarea aria-label="Message" placeholder="Message your crew…" rows={2} value={text} disabled={busy}
        onChange={(e) => setText(e.target.value)} />
      <button className="sf-btn sf-primary" disabled={busy || !text.trim()}>Send</button>
      {error && <p role="alert">{error}</p>}
    </form>
  </section>;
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

  return <section aria-label="Approval requests">
    <h2>Pending approvals</h2>
    {error && <p role="alert">{error}</p>}
    {!pending.length && <p>No pending approval requests.</p>}
    {pending.map((request) => <article className="sf-phone-card" key={request.id}>
      <h3>{request.action.description}</h3>
      <p>@{request.requested_by} → @{request.target_agent} · {request.action.kind}</p>
      {request.action.command && <pre>{request.action.command}</pre>}
      {!!request.action.paths.length && <ul>{request.action.paths.map((path, i) => <li key={i}>{path}</li>)}</ul>}
      <div className="sf-phone-actions">
        <button className="sf-btn sf-primary" disabled={busy || (!!reviewed && reviewed.id !== request.id)}
          aria-expanded={reviewed?.id === request.id} onClick={(e) => {
            if (!reviewed && !dispatching.current) setReview({ id: request.id, trigger: e.currentTarget });
          }}>Approve</button>
        <button className="sf-btn" disabled={busy || !!reviewed} onClick={() => void decide(request.id, false)}>Deny</button>
      </div>
      {reviewed?.id === request.id && <ActionConfirmation title="Approve request?"
        description={`“${request.action.description}” from @${request.requested_by} for @${request.target_agent} in ${crew.state.summary.name}.`}
        confirmLabel="Confirm approval" onCancel={() => { setReview(undefined); reviewed.trigger.focus(); }}
        onConfirm={() => void decide(request.id, true)} />}
    </article>)}
    {Object.values(decisions).map((a) => <p key={a.id} role="status">{a.action.description}: {a.status}</p>)}
  </section>;
}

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
  return <section aria-label="Trust desktop">
    <p>This phone ignores gate requests until you trust your desktop. Pick it and type the fingerprint shown in the desktop's Pair phone panel.</p>
    <label>Desktop
      <select value={owner} onChange={e => setOwner(e.target.value)}>
        <option value="">Select the desktop…</option>
        {devices.map(d => <option key={d.id} value={d.id}>{d.name}</option>)}
      </select>
    </label>
    <label>Fingerprint shown on the desktop
      <input value={typed} onChange={e => setTyped(e.target.value)} autoComplete="off" spellCheck={false} />
    </label>
    {error && <p role="alert">{error}</p>}
    <button type="button" className="sf-btn sf-primary" disabled={busy || !owner || !typed.trim()} onClick={() => void trust()}>Trust this desktop</button>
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

  return <section aria-label="Signed gates">
    <h2>Gate requests</h2>
    {info && <p>This phone's fingerprint (enter it on the desktop to pair): <code>{info.fingerprint}</code></p>}
    {info && info.trusted_owner === null && <TrustOwner workspaceId={workspaceId}
      devices={devices.filter(d => d.id !== info.device_id)} onTrusted={() => { setInfoTick(t => t + 1); refresh(); }} />}
    {error && <p role="alert">{error}</p>}
    {!first && <p>No pending gate requests. Keep this app open to receive them.</p>}
    {first && !view && !error && <p role="status">Loading request…</p>}
    {view && <GateReview key={view.request.id} view={view} targetCurrent={view.target_current}
      materialComplete={view.material_complete} onCancel={() => setView(null)}
      onApprove={async v => { await gates.gateDecide(workspaceId, v.request.id, true); refresh(); }}
      onReject={async v => { await gates.gateDecide(workspaceId, v.request.id, false); refresh(); }} />}
  </section>;
}

export function Companion() {
  const crew = useMobileWorkspace();
  const { state } = crew;
  const [tab, setTab] = useState<(typeof TABS)[number]>("Feed");
  const [joining, setJoining] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [about, setAbout] = useState(false);
  const [theme, setTheme] = useState<ThemeName>(loadTheme);
  useEffect(() => { applyTheme(theme); }, [theme]);
  const joined = state ? { ...crew, state } : undefined;
  const pendingGates = useGateRequests(state?.summary.id);

  return <main className="sf-phone">
    <header className="sf-phone-top">
      <div><h1>SentFinder</h1><small>{state ? `${state.peers.filter((p) => p.connection !== "offline").length} connected` : "iPhone companion"}</small></div>
      <div className="sf-phone-top-actions">
        <button className="sf-btn" onClick={() => setTheme(toggleTheme(theme))}>Theme</button>
        <button className="sf-btn" aria-expanded={about} onClick={() => setAbout(!about)}>About</button>
      </div>
    </header>
    {about && <div className="sf-phone-body"><About close={() => setAbout(false)} /></div>}
    {!about && <>
    {state && !joining && <div className="sf-phone-switch">
      <select aria-label="Workspace" value={state.summary.id} disabled={switching} onChange={(e) => {
        setSwitching(true);
        setTab("Feed");
        void crew.switchTo(e.target.value).finally(() => setSwitching(false));
      }}>
        {crew.workspaces.map((ws) => <option key={ws.id} value={ws.id}>{ws.name}</option>)}
      </select>
      <button className="sf-btn" disabled={switching} onClick={() => setJoining(true)}>Join another</button>
    </div>}
    {crew.error && <p className="sf-phone-alert" role="alert">{crew.error}</p>}
    {crew.loading || switching ? <p role="status">{switching ? "Opening workspace…" : "Loading workspaces…"}</p> : !joined || joining ? <div className="sf-phone-body">
      <JoinForm cancel={state ? () => setJoining(false) : undefined} join={async (code) => {
        if (!api.isTauri()) throw new Error("Open the native iPhone app to join a workspace.");
        const summary = import.meta.env.VITE_SENTFINDER_IOS === "1" || import.meta.env.TAURI_ENV_PLATFORM === "ios"
          ? await invokeCommand<WorkspaceSummary>("mobile_join", { code })
          : await api.joinWorkspace(code, "");
        await crew.adopt(summary);
        setJoining(false);
        setTab("Feed");
      }} />
    </div> : <>
      <div className="sf-phone-body" key={joined.state.summary.id}>
        {tab === "Feed" && <Feed crew={joined} />}
        {tab === "Activity" && <Activity state={joined.state} />}
        {tab === "Approvals" && <Approvals crew={joined} />}
        {tab === "Gates" && <Gates workspaceId={joined.state.summary.id} ids={pendingGates.ids} refresh={pendingGates.refresh}
          devices={joined.state.workspace.devices} />}
        {tab === "Statistics" && <Statistics workspaceId={joined.state.summary.id} events={crew.events}
          tasks={joined.state.tasks} approvals={joined.state.approvals} />}
      </div>
      <nav className="sf-phone-nav" aria-label="Companion views">
        {TABS.map((name) => <button key={name} className="sf-btn" aria-current={tab === name ? "page" : undefined}
          onClick={() => setTab(name)}>{name === "Gates" && pendingGates.ids.length ? `Gates (${pendingGates.ids.length})` : name}</button>)}
      </nav>
    </>}
    </>}
  </main>;
}
