import { useEffect, useRef, useState } from "react";
import * as api from "../lib/api";
import { applyTheme, loadTheme, toggleTheme, type ThemeName } from "../lib/theme";
import type { ApprovalRequest, WorkspaceSummary } from "../lib/types";
import { ActionConfirmation } from "./ActionConfirmation";
import { Activity } from "./Activity";
import { JoinForm } from "./JoinForm";
import { Statistics } from "./Statistics";
import { invokeCommand } from "./capabilities";
import { useMobileWorkspace, type MobileWorkspace } from "./useMobileWorkspace";
import "./companion.css";

const TABS = ["Feed", "Activity", "Approvals", "Statistics"] as const;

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

export function Companion() {
  const crew = useMobileWorkspace();
  const { state } = crew;
  const [tab, setTab] = useState<(typeof TABS)[number]>("Feed");
  const [joining, setJoining] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [theme, setTheme] = useState<ThemeName>(loadTheme);
  useEffect(() => { applyTheme(theme); }, [theme]);
  const joined = state ? { ...crew, state } : undefined;

  return <main className="sf-phone">
    <header className="sf-phone-top">
      <div><h1>SentFinder</h1><small>{state ? `${state.peers.filter((p) => p.connection !== "offline").length} connected` : "iPhone companion"}</small></div>
      <button className="sf-btn" onClick={() => setTheme(toggleTheme(theme))}>Theme</button>
    </header>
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
        {tab === "Statistics" && <Statistics workspaceId={joined.state.summary.id} events={crew.events}
          tasks={joined.state.tasks} approvals={joined.state.approvals} />}
      </div>
      <nav className="sf-phone-nav" aria-label="Companion views">
        {TABS.map((name) => <button key={name} className="sf-btn" aria-current={tab === name ? "page" : undefined}
          onClick={() => setTab(name)}>{name}</button>)}
      </nav>
    </>}
  </main>;
}
