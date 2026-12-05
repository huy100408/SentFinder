import { useEffect, useState } from "react";
import * as api from "../lib/api";
import type { LlmSettings } from "../lib/types";

export function FinderModelSettings({ value, onSaved }: { value: LlmSettings | null; onSaved: (s: LlmSettings) => void }) {
  const [base, setBase] = useState(value?.base_url ?? "");
  const [model, setModel] = useState(value?.model ?? "");
  const [fallback, setFallback] = useState(value?.fallback_model ?? "");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { if (value) { setBase(value.base_url); setModel(value.model); setFallback(value.fallback_model ?? ""); } }, [value]);
  return <form className="lf-form" onSubmit={async (e) => {
    e.preventDefault(); setBusy(true); setError("");
    try { const next = await api.saveLlmSettings(base.trim(), model.trim(), key.trim() || null, fallback.trim()); setKey(""); onSaved(next); }
    catch { setError("Could not save settings. Verify the base URL and model."); }
    finally { setBusy(false); }
  }}>
    <p className="lf-note">Use an OpenAI-compatible endpoint. {value?.source === "env" && "Environment settings take precedence over saved settings."}</p>
    <label>Base URL<input className="lf-input" type="url" required placeholder="https://tokenharbor.ai/v1" value={base} onChange={(e) => setBase(e.target.value)} /></label>
    <label>Model<input className="lf-input" required placeholder="deepseek-v4.1-flash:free" value={model} onChange={(e) => setModel(e.target.value)} /></label>
    <label>Backup model (optional)<input className="lf-input" value={fallback} onChange={(e) => setFallback(e.target.value)} /><small>Retries once on a quota or rate limit using this model on the same endpoint.</small></label>
    <label>API key <small>{value?.has_key ? "Key is set" : value ? "No key set" : "Key status unavailable"}</small><input className="lf-input" autoComplete="new-password" type="password" value={key} placeholder={value?.has_key ? "Leave blank to keep existing key" : "Enter API key"} onChange={(e) => setKey(e.target.value)} /></label>
    <button type="submit" className="lf-btn lf-btn-primary" disabled={busy}>{busy ? "Saving…" : "Save settings"}</button>
    {error && <p role="alert" className="lf-error">{error}</p>}
  </form>;
}
