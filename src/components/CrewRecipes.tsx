import { useEffect, useState } from 'react';
import '../styles/plans.css';
import { recipeActivate, recipeList, recipePreview, recipeRequestApproval, type RecipePreview, type RecipeV1 } from '../lib/recipes';
import type { PlanV1 } from '../lib/plans';

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function CrewRecipes({ workspaceId, onDraft }: { workspaceId: string; onDraft?: (plan: PlanV1) => void }) {
  const [recipes, setRecipes] = useState<RecipeV1[]>([]);
  const [preview, setPreview] = useState<RecipePreview | null>(null);
  const [goal, setGoal] = useState('');
  const [reviewedHash, setReviewedHash] = useState('');
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<PlanV1 | null>(null);

  useEffect(() => {
    let live = true;
    void recipeList().then((r) => { if (live) setRecipes(r); }).catch((e) => { if (live) setProblem(message(e)); });
    return () => { live = false; };
  }, []);

  const run = async (fn: () => Promise<void>) => {
    setBusy(true); setProblem('');
    try { await fn(); } catch (e) { setProblem(message(e)); } finally { setBusy(false); }
  };
  const blocked = !!preview && preview.blockers.length > 0;

  return <section className="cr" aria-label="Crew recipes">
    <h2>Crew recipes</h2>
    <p className="cr-muted">A recipe previews what it needs. Activating one creates a Draft plan only: nothing runs and no device is trusted.</p>
    <div className="cr-grid">
      {recipes.map((r) => <div className="cr-card" key={r.id}>
        <strong>{r.name}</strong>
        <span className="cr-muted">{r.template.description}</span>
        <div className="gp-row">
          <button type="button" className="cr-btn" disabled={busy} aria-label={`Preview ${r.name}`}
            onClick={() => run(async () => { setCreated(null); setReviewedHash(''); setPreview(await recipePreview(workspaceId, r)); })}>Preview</button>
        </div>
      </div>)}
    </div>
    {preview && <div className="cr-card" aria-label="Recipe preview">
      <strong>{preview.recipe.name}</strong>
      <div><span className="cr-muted">Required tools</span>
        <ul>{preview.tools.map((t) => <li key={t.id}>{t.id}: <span className={t.found ? 'cr-found' : 'cr-missing'}>{t.found ? 'found' : 'missing'}</span></li>)}</ul>
      </div>
      <div><span className="cr-muted">Permissions</span><ul>{preview.permissions.map((p) => <li key={p}>{p}</li>)}</ul></div>
      <div><span className="cr-muted">Budget</span><ul>{preview.budget_assumptions.map((b) => <li key={b}>{b}</li>)}</ul></div>
      <div><span className="cr-muted">Gates</span><ul>{preview.gates.map((g) => <li key={g}>{g}</li>)}</ul></div>
      {blocked && <div role="alert" className="gp-error">Blocked: {preview.blockers.join('; ')}</div>}
      <label><span className="cr-muted">Goal for this crew</span>
        <textarea aria-label="Recipe goal" value={goal} onChange={(e) => setGoal(e.target.value)} />
      </label>
      <div className="gp-hash">Recipe fingerprint: <code>{preview.sha256}</code></div>
      <div className="gp-row">
        <button type="button" className="cr-btn" disabled={busy || blocked || reviewedHash === preview.sha256}
          onClick={() => run(async () => { await recipeRequestApproval(workspaceId, preview.recipe); setReviewedHash(preview.sha256); })}>Confirm I reviewed this recipe</button>
        <button type="button" className="cr-btn cr-btn-primary" disabled={busy || blocked || reviewedHash !== preview.sha256 || !goal.trim()}
          onClick={() => run(async () => { const p = await recipeActivate(workspaceId, preview.recipe, preview.sha256, goal); setCreated(p); onDraft?.(p); })}>Create draft plan</button>
      </div>
      {created && <p role="status">Draft plan created with {created.tasks.length} tasks. Review and approve it before anything runs.</p>}
    </div>}
    {problem && <p role="alert" className="gp-error">{problem}</p>}
  </section>;
}
