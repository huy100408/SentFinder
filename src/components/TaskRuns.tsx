import { useCallback, useEffect, useRef, useState } from "react";
import { pickFolder } from "../lib/api";
import { planList, type PlanTask, type PlanV1 } from "../lib/plans";
import {
  RUN_LABEL, showArg, taskMerge, taskPrepareWorktree, taskRecordReview, taskRunGates, taskRunGet, taskRunPreview, type TaskRunV1,
} from "../lib/taskRuns";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

function TaskRow({ workspaceId, plan, task }: { workspaceId: string; plan: PlanV1; task: PlanTask }) {
  const [run, setRun] = useState<TaskRunV1 | null>(null);
  const [repo, setRepo] = useState("");
  const [argv, setArgv] = useState<string[][] | null>(null);
  const [summary, setSummary] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const lock = useRef(false);
  useEffect(() => { void taskRunGet(workspaceId, plan.id, task.id).then(setRun).catch((e) => setError(msg(e))); }, [workspaceId, plan.id, task.id]);
  const act = async (fn: () => Promise<TaskRunV1 | void>) => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError("");
    try { const r = await fn(); if (r) setRun(r); } catch (e) { setError(msg(e)); } finally { lock.current = false; setBusy(false); }
  };
  const status = run?.status;
  const subject = run?.test?.subject_sha256;
  return (
    <li className="taskrun" aria-label={`Task ${task.title}`}>
      <h4>{task.title}</h4>
      <p>Author @{task.assigned_agent} · Reviewer @{task.reviewer_agent} · {status ? RUN_LABEL[status] : "No worktree yet"}</p>
      {(!run || status === "failed" || status === "blocked") && (
        <div className="taskrun-actions">
          <button type="button" disabled={busy} onClick={() => void act(async () => { const p = await pickFolder(); if (p) setRepo(p); })}>Choose repo folder</button>
          {repo && <code>{repo}</code>}
          <button type="button" disabled={busy || !repo} onClick={() => void act(() => taskPrepareWorktree(workspaceId, plan.id, task.id, repo))}>Prepare worktree</button>
        </div>
      )}
      {run && ["running", "failed", "reviewing", "awaiting_merge"].includes(status!) && !argv && (
        <button type="button" disabled={busy || task.test_commands.length === 0}
          onClick={() => void act(async () => { setArgv(await taskRunPreview(workspaceId, plan.id, task.id)); })}>Run checks</button>
      )}
      {argv && (
        <div className="taskrun-confirm" role="group" aria-label="Confirm checks">
          <p>These commands will run on this computer, in the task worktree (no shell, limited environment):</p>
          <ul>{argv.map((a, i) => <li key={i}><code>{a.map(showArg).join(" ")}</code></li>)}</ul>
          <button type="button" disabled={busy} onClick={() => void act(async () => { const r = await taskRunGates(workspaceId, plan.id, task.id, true); setArgv(null); return r; })}>Run these commands</button>
          <button type="button" disabled={busy} onClick={() => setArgv(null)}>Cancel</button>
        </div>
      )}
      {status === "reviewing" && subject && (
        <div className="taskrun-review">
          <p>Read @{task.reviewer_agent}&apos;s report in the feed or handoff, then record the verdict. It is saved as an operator-confirmed review by @{task.reviewer_agent}.</p>
          <label>Review summary<textarea value={summary} maxLength={2000} onChange={(e) => setSummary(e.target.value)} /></label>
          <button type="button" disabled={busy || !summary.trim()} onClick={() => void act(() => taskRecordReview(workspaceId, plan.id, task.id, subject, true, summary))}>Confirm review: pass</button>
          <button type="button" disabled={busy || !summary.trim()} onClick={() => void act(() => taskRecordReview(workspaceId, plan.id, task.id, subject, false, summary))}>Confirm review: fail</button>
        </div>
      )}
      {status === "awaiting_merge" && (
        <div className="taskrun-actions">
          <p>Approve the delivery in the Inbox first, then merge.</p>
          <button type="button" disabled={busy} onClick={() => void act(() => taskMerge(workspaceId, plan.id, task.id))}>Merge</button>
        </div>
      )}
      {error && <p role="alert" className="delivery-bad">{error}</p>}
    </li>
  );
}

export function TaskRuns({ workspaceId }: { workspaceId: string }) {
  const [plans, setPlans] = useState<PlanV1[] | null>(null);
  const [error, setError] = useState("");
  const refresh = useCallback(async () => {
    try { setPlans((await planList(workspaceId)).filter((p) => p.state === "running" || p.state === "blocked")); setError(""); } catch (e) { setError(msg(e)); }
  }, [workspaceId]);
  useEffect(() => { void refresh(); }, [refresh]);
  return (
    <section className="taskruns" aria-label="Task runs">
      <header><h2>Runs</h2><button type="button" onClick={() => void refresh()}>Refresh</button></header>
      {error && <p role="alert" className="delivery-bad">{error}</p>}
      {plans === null && !error && <p>Loading…</p>}
      {plans?.length === 0 && <p>No started plans. Approve and start a plan first.</p>}
      {plans?.map((p) => (
        <div key={p.id}>
          <h3>{p.goal}</h3>
          <ul>{p.tasks.map((t) => <TaskRow key={t.id} workspaceId={workspaceId} plan={p} task={t} />)}</ul>
        </div>
      ))}
    </section>
  );
}
