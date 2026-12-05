import { useEffect, useState } from 'react';
import '../styles/plans.css';
import {
  STATE_LABEL, isLocked, planApprove, planCreate, planGet, planHash, planRequestApproval, planSave, planStart, planValidate,
  type PlanTask, type PlanV1,
} from '../lib/plans';

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function GoalPlan({ workspaceId, initialPlan = null, onPlan }: { workspaceId: string; initialPlan?: PlanV1 | null; onPlan?: (plan: PlanV1) => void }) {
  const [goal, setGoal] = useState('');
  const [saved, setSaved] = useState<PlanV1 | null>(initialPlan);
  const [draft, setDraft] = useState<PlanV1 | null>(initialPlan);
  const [errors, setErrors] = useState<string[]>([]);
  const [problem, setProblem] = useState('');
  const [hash, setHash] = useState('');
  const [busy, setBusy] = useState(false);

  const dirty = !!draft && !!saved && JSON.stringify(draft) !== JSON.stringify(saved);
  const locked = !!draft && isLocked(draft.state);

  useEffect(() => {
    if (!draft) return;
    let live = true;
    void planValidate(draft).then((e) => { if (live) setErrors(e); }).catch((e) => { if (live) setErrors([message(e)]); });
    return () => { live = false; };
  }, [draft]);

  const adopt = (p: PlanV1) => { setSaved(p); setDraft(p); setHash(''); onPlan?.(p); };
  const run = async (fn: () => Promise<void>) => {
    setBusy(true); setProblem('');
    try { await fn(); } catch (e) { setProblem(message(e)); } finally { setBusy(false); }
  };

  const edit = (patch: Partial<PlanV1>) => setDraft((d) => (d ? { ...d, ...patch } : d));
  const editTask = (i: number, patch: Partial<PlanTask>) => setDraft((d) => (d ? { ...d, tasks: d.tasks.map((t, j) => (j === i ? { ...t, ...patch } : t)) } : d));
  const removeTask = (i: number) => setDraft((d) => {
    if (!d) return d;
    const id = d.tasks[i].id;
    return { ...d, tasks: d.tasks.filter((_, j) => j !== i).map((t) => ({ ...t, depends_on: t.depends_on.filter((x) => x !== id) })) };
  });
  const addTask = () => setDraft((d) => (d ? {
    ...d,
    tasks: [...d.tasks, { id: '', title: 'New task', objective: 'Describe the work', assigned_agent: d.tasks[0]?.assigned_agent ?? '', assigned_device_id: d.tasks[0]?.assigned_device_id ?? '', depends_on: [], test_commands: [], reviewer_agent: d.tasks[0]?.reviewer_agent ?? '', reviewer_device_id: d.tasks[0]?.reviewer_device_id ?? '' }],
  } : d));

  if (!draft) {
    return <section className="gp" aria-label="Goal plan">
      <h2>One goal, one crew plan</h2>
      <label>
        <span className="cr-muted">One line per step. Each line becomes an editable task; nothing starts until you approve.</span>
        <textarea aria-label="Goal" value={goal} onChange={(e) => setGoal(e.target.value)} placeholder={'Add a login page\nWrite tests for it'} />
      </label>
      <div className="gp-row">
        <button type="button" className="gp-btn gp-btn-primary" disabled={busy || !goal.trim()} onClick={() => run(async () => adopt(await planCreate(workspaceId, goal)))}>Create draft plan</button>
      </div>
      {problem && <p role="alert" className="gp-error">{problem}</p>}
    </section>;
  }

  const taskTitle = (id: string) => draft.tasks.find((t) => t.id === id)?.title ?? id;
  const reviewable = !dirty && errors.length === 0 && draft.state === 'draft';

  return <section className="gp" aria-label="Goal plan">
    <div className="gp-row">
      <h2>Plan</h2>
      <span className="gp-state">{STATE_LABEL[draft.state]}</span>
      <span className="cr-muted">revision {draft.revision}</span>
    </div>
    <label><span className="cr-muted">Goal</span>
      <textarea aria-label="Plan goal" value={draft.goal} disabled={locked} onChange={(e) => edit({ goal: e.target.value })} />
    </label>
    {draft.tasks.map((t, i) => <div className="gp-task" key={t.id || `new-${i}`} aria-label={`Task ${i + 1}`}>
      <label><span>Title</span><input aria-label={`Task ${i + 1} title`} value={t.title} disabled={locked} onChange={(e) => editTask(i, { title: e.target.value })} /></label>
      <label><span>Objective</span><textarea aria-label={`Task ${i + 1} objective`} value={t.objective} disabled={locked} onChange={(e) => editTask(i, { objective: e.target.value })} /></label>
      <div className="gp-row">
        <label><span>Agent</span><input aria-label={`Task ${i + 1} agent`} value={t.assigned_agent} disabled={locked} onChange={(e) => editTask(i, { assigned_agent: e.target.value })} /></label>
        <label><span>Reviewer</span><input aria-label={`Task ${i + 1} reviewer`} value={t.reviewer_agent} disabled={locked} onChange={(e) => editTask(i, { reviewer_agent: e.target.value })} /></label>
      </div>
      <label><span>Checks to run (one per line; SentFinder does not execute these)</span>
        <textarea aria-label={`Task ${i + 1} checks`} value={t.test_commands.join('\n')} disabled={locked} onChange={(e) => editTask(i, { test_commands: e.target.value.split('\n').map((s) => s.trim()).filter(Boolean) })} />
      </label>
      {draft.tasks.length > 1 && <fieldset className="gp-deps" disabled={locked}><legend className="cr-muted">Waits for</legend>
        {draft.tasks.filter((o) => o.id && o.id !== t.id).map((o) => <label key={o.id}>
          <input type="checkbox" aria-label={`Task ${i + 1} waits for ${o.title}`} checked={t.depends_on.includes(o.id)}
            onChange={(e) => editTask(i, { depends_on: e.target.checked ? [...t.depends_on, o.id] : t.depends_on.filter((x) => x !== o.id) })} />{o.title}
        </label>)}
      </fieldset>}
      {t.depends_on.length > 0 && <span className="cr-muted">Starts after: {t.depends_on.map(taskTitle).join(', ')}</span>}
      {!locked && draft.tasks.length > 1 && <div className="gp-row"><button type="button" className="gp-btn" onClick={() => removeTask(i)}>Remove task {i + 1}</button></div>}
    </div>)}
    {!locked && <div className="gp-row"><button type="button" className="gp-btn" onClick={addTask}>Add task</button></div>}
    <div className="gp-row">
      <label><span className="cr-muted">Token budget </span>
        <input aria-label="Token budget" type="number" min={1} disabled={locked} value={draft.budget.max_tokens ?? ''} onChange={(e) => edit({ budget: { ...draft.budget, max_tokens: e.target.value ? Number(e.target.value) : null } })} />
      </label>
      <label><span className="cr-muted">Dollar cap </span>
        <input aria-label="Dollar cap" type="number" min={0} step="0.01" disabled={locked} value={draft.budget.max_usd ?? ''} onChange={(e) => edit({ budget: { ...draft.budget, max_usd: e.target.value ? Number(e.target.value) : null } })} />
      </label>
    </div>
    {draft.budget.max_usd != null && <p className="cr-muted">A dollar cap can&apos;t be enforced (no verified pricing), so starting will be refused. Use a token budget.</p>}
    {errors.map((e) => <p key={e} role="alert" className="gp-error">{e}</p>)}
    {problem && <p role="alert" className="gp-error">{problem}</p>}
    {draft.state === 'awaiting_approval' && !dirty && <div className="gp-hash" aria-label="Approval hash">
      Approving binds this exact plan: <code>{hash || 'hash loads on review'}</code>
    </div>}
    <div className="gp-row">
      <button type="button" className="gp-btn" disabled={busy || !dirty || locked} onClick={() => run(async () => adopt(await planSave(workspaceId, draft)))}>Save changes</button>
      <button type="button" className="gp-btn" disabled={busy || !reviewable} onClick={() => run(async () => { await planRequestApproval(workspaceId, draft.id); adopt(await planGet(workspaceId, draft.id)); })}>Request approval</button>
      {draft.state === 'awaiting_approval' && !dirty && !hash && <button type="button" className="gp-btn" disabled={busy} onClick={() => run(async () => setHash(await planHash(draft)))}>Review approval hash</button>}
      {draft.state === 'awaiting_approval' && !dirty && hash && <button type="button" className="gp-btn gp-btn-primary" disabled={busy} onClick={() => run(async () => adopt(await planApprove(workspaceId, draft.id, hash)))}>Approve on this desktop</button>}
      {['approved', 'running', 'blocked'].includes(draft.state) && !dirty && <button type="button" className="gp-btn gp-btn-primary" disabled={busy} onClick={() => run(async () => adopt(await planStart(workspaceId, draft.id)))}>{draft.state === 'approved' ? 'Start crew' : 'Dispatch ready tasks'}</button>}
    </div>
    {dirty && !locked && <p className="cr-muted">Unsaved edits. Saving returns the plan to Draft; any earlier approval no longer applies.</p>}
  </section>;
}
