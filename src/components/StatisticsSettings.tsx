import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { errorText, getBudgets, getPrices, setBudgets, setPrices, type Budget, type Price } from "../lib/stats";

const priceFields = [
  ["input_per_m", "Input"], ["output_per_m", "Output"], ["cache_read_per_m", "Cache read"], ["cache_write_per_m", "Cache write"],
] as const;

function useSettings<T>(workspaceId: string, load: (id: string) => Promise<T[]>) {
  const [rows, setRows] = useState<T[] | null>(null);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [saving, setSaving] = useState(false);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    void load(workspaceId).then((value) => { if (active) setRows(value); }, (e) => { if (active) setError(errorText(e)); });
    return () => { active = false; };
  }, [attempt, load, workspaceId]);
  return {
    rows, setRows, error, status, saving,
    retry: () => { setError(""); setAttempt((n) => n + 1); },
    async save(write: () => Promise<T[]>, success: string, refresh: () => Promise<void>) {
      setSaving(true); setError(""); setStatus("");
      try { setRows(await write()); setStatus(success); void refresh(); }
      catch (e) { setError(errorText(e)); }
      finally { setSaving(false); }
    },
  };
}

function Editor({ label, error, status, retry, loading, onSubmit, children }: {
  label: string; error: string; status: string; loading: boolean; retry: () => void; onSubmit: (e: FormEvent) => void; children: ReactNode;
}) {
  return <form className="st-editor" aria-label={label} onSubmit={onSubmit}>
    {error && <p role="alert" className="st-error">{error}{loading && <> <button type="button" className="sf-btn" onClick={retry}>Retry</button></>}</p>}
    {loading ? !error && <p role="status">Loading {label.toLowerCase()}…</p> : children}
    {status && <p role="status" aria-label={label}>{status}</p>}
  </form>;
}

type SettingsProps = { workspaceId: string; onSaved: () => Promise<void> };

function PriceEditor({ workspaceId, onSaved }: SettingsProps) {
  const x = useSettings(workspaceId, getPrices);
  const rows = x.rows ?? [];
  const save = (prices: Price[], label = "Prices saved.") => void x.save(() => setPrices(workspaceId, prices), label, onSaved);
  const edit = (index: number, edited: Partial<Price>) => x.setRows(rows.map((p, i) => index === i ? { ...p, ...edited } : p));
  const moveUp = (index: number) => {
    const next = [...rows];
    [next[index - 1], next[index]] = [next[index], next[index - 1]];
    x.setRows(next);
  };
  return <Editor label="Price settings" error={x.error} status={x.status} loading={!x.rows} retry={x.retry} onSubmit={(e) => { e.preventDefault(); save(rows); }}>
    <p className="st-note">USD per million tokens. The first matching model pattern wins; use * as a wildcard. Price changes affect future estimates, not saved rollups.</p>
    <fieldset disabled={x.saving} className="st-fields">
      {rows.map((p, i) => <div className="st-price-row st-edit-row" key={i}>
        <label>Model pattern<input aria-label={`Model pattern ${i + 1}`} required value={p.model} onChange={(e) => edit(i, { model: e.target.value })} /></label>
        {priceFields.map(([field, name]) => <label key={field}>{name}<input aria-label={`${name} price ${i + 1}`} type="number" min="0" max="100000" step="any" value={Number.isFinite(p[field]) ? p[field] : ""} required onChange={(e) => edit(i, { [field]: e.target.valueAsNumber })} /></label>)}
        <div className="st-row-buttons"><button type="button" className="sf-btn" aria-label={`Move price ${i + 1} up`} disabled={!i} onClick={() => moveUp(i)}>↑</button><button type="button" className="sf-btn" aria-label={`Remove price ${i + 1}`} onClick={() => x.setRows(rows.filter((_, k) => k !== i))}>Remove</button></div>
      </div>)}
      <div className="st-tools">
        <button type="button" className="sf-btn" onClick={() => x.setRows([...rows, { model: "", input_per_m: 0, output_per_m: 0, cache_read_per_m: 0, cache_write_per_m: 0 }])}>Add price</button>
        <button type="submit" className="sf-btn sf-primary" disabled={!rows.length}>Save prices</button>
        <button type="button" className="sf-btn" onClick={() => save([], "Default prices restored.")}>Restore defaults</button>
      </div>
    </fieldset>
  </Editor>;
}

function BudgetEditor({ workspaceId, agents, onSaved }: SettingsProps & { agents: string[] }) {
  const x = useSettings(workspaceId, getBudgets);
  const rows = x.rows ?? [];
  const edit = (index: number, edited: Partial<Budget>) => x.setRows(rows.map((b, i) => index === i ? { ...b, ...edited } : b));
  const save = () => void x.save(async () => {
    if (rows.some((b) => b.daily_tokens !== null && !Number.isSafeInteger(b.daily_tokens))) throw new Error("Use a whole number of tokens within the allowed range.");
    return setBudgets(workspaceId, rows);
  }, "Budgets saved.", onSaved);
  return <Editor label="Budget settings" error={x.error} status={x.status} loading={!x.rows} retry={x.retry} onSubmit={(e) => { e.preventDefault(); save(); }}>
    <p className="st-note">Enter an agent handle or * for agents without their own budget. Leave a limit blank to omit it. Changes sync to the workspace.</p>
    <datalist id="st-budget-agents">{agents.map((a) => <option key={a} value={a} />)}<option value="*" /></datalist>
    <fieldset disabled={x.saving} className="st-fields">
      {rows.map((b, i) => <div className="st-budget-edit-row st-edit-row" key={i}>
        <label>Agent<input list="st-budget-agents" aria-label={`Agent ${i + 1}`} value={b.agent} required onChange={(e) => edit(i, { agent: e.target.value })} /></label>
        <label>Daily USD limit<input aria-label={`Daily USD limit ${i + 1}`} type="number" min="0.000001" max="1000000" step="any" value={b.daily_usd ?? ""} onChange={(e) => edit(i, { daily_usd: e.target.value === "" ? null : e.target.valueAsNumber })} /></label>
        <label>Daily token limit<input aria-label={`Daily token limit ${i + 1}`} type="number" min="1" max={Number.MAX_SAFE_INTEGER} step="1" value={b.daily_tokens ?? ""} onChange={(e) => edit(i, { daily_tokens: e.target.value === "" ? null : e.target.valueAsNumber })} /></label>
        <button type="button" className="sf-btn" aria-label={`Remove budget ${i + 1}`} onClick={() => x.setRows(rows.filter((_, k) => k !== i))}>Remove</button>
      </div>)}
      <div className="st-tools">
        <button type="button" className="sf-btn" onClick={() => x.setRows([...rows, { agent: agents.find((a) => !rows.some((b) => b.agent === a)) ?? "", daily_usd: null, daily_tokens: null }])}>Add budget</button>
        <button type="submit" className="sf-btn sf-primary">Save budgets</button>
      </div>
    </fieldset>
  </Editor>;
}

export function StatisticsSettings(props: SettingsProps & { agents: string[] }) {
  const [open, setOpen] = useState<"prices" | "budgets" | null>(null);
  return <section className="st-card" aria-labelledby="st-settings">
    <h3 id="st-settings">Workspace usage settings</h3>
    <div className="st-tools">
      <button className="sf-btn" type="button" aria-expanded={open === "prices"} onClick={() => setOpen(open === "prices" ? null : "prices")}>Edit prices</button>
      <button className="sf-btn" type="button" aria-expanded={open === "budgets"} onClick={() => setOpen(open === "budgets" ? null : "budgets")}>Edit budgets</button>
    </div>
    {open === "prices" && <PriceEditor {...props} />}
    {open === "budgets" && <BudgetEditor {...props} />}
  </section>;
}
