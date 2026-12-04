import { useEffect, useState } from "react";
import { ArrowUp, Play, Plus, Sparkles, Trash2, X } from "lucide-react";
import { Modal } from "./Modal";
import * as api from "../lib/api";
import type { Pipeline, PipelineStep, Platform } from "../lib/types";

const PRESET: Pipeline = {
  id: "preset-codex-hermes",
  name: "Build → Hermes verify",
  steps: [
    {
      agent: "codex",
      device_hint: "windows",
      prompt: "Build and test this workspace. Attach a screenshot of the result.",
      attach_previous: true,
    },
    {
      agent: "hermes",
      device_hint: "macos",
      prompt: "Read the previous report and screenshot. Verify the build.",
      attach_previous: true,
    },
    {
      agent: "hermes",
      device_hint: "macos",
      prompt: "Post a summary of verification to the feed.",
      attach_previous: true,
    },
  ],
};

/** Pipeline builder rendered inside the shared spring Modal. `open` defaults to true (mount = open). */
export function PipelineBuilder({
  workspaceId,
  pipelines,
  onClose,
  open = true,
}: {
  workspaceId: string;
  pipelines: Pipeline[];
  onClose: () => void;
  open?: boolean;
}) {
  const [draft, setDraft] = useState<Pipeline[]>(pipelines);
  const [input, setInput] = useState("");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (open) { setDraft(pipelines); setInput(""); setError(""); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  function addPreset() {
    setDraft((d) => [...d, { ...PRESET, id: crypto.randomUUID(), steps: PRESET.steps.map((s) => ({ ...s })) }]);
  }
  function addBlank() {
    setDraft((d) => [
      ...d,
      { id: crypto.randomUUID(), name: "New pipeline", steps: [{ agent: "hermes", device_hint: null, prompt: "", attach_previous: true }] },
    ]);
  }
  function patchPipeline(pi: number, change: (p: Pipeline) => Pipeline) {
    setDraft((d) => d.map((p, j) => (j === pi ? change(p) : p)));
  }
  function updateStep(pi: number, si: number, patch: Partial<PipelineStep>) {
    patchPipeline(pi, (p) => ({ ...p, steps: p.steps.map((s, k) => (k === si ? { ...s, ...patch } : s)) }));
  }
  async function save() {
    setSaving(true); setError("");
    try { await api.savePipelines(workspaceId, draft); onClose(); }
    catch { setError("Could not save the pipelines. Try again."); }
    finally { setSaving(false); }
  }
  async function run(id: string) {
    setError("");
    try { await api.triggerPipeline(workspaceId, id, input); }
    catch { setError("Could not start the pipeline. Save it first, then run it."); }
  }

  return (
    <Modal open={open} onClose={onClose} title="Pipelines" wide>
      <p className="lf-muted">Chain agents: each step can pick up the previous step&apos;s report.</p>
      {draft.length === 0 && <p className="lf-empty-line">No pipelines yet. Add one, or start from a preset.</p>}
      <div className="lf-cards">
        {draft.map((p, pi) => (
          <div key={p.id} className="lf-card">
            <div className="lf-row lf-row-between">
              <input className="lf-input lf-title-input" aria-label="Pipeline name" value={p.name} onChange={(e) => patchPipeline(pi, (x) => ({ ...x, name: e.target.value }))} />
              <button type="button" className="lf-danger-link" onClick={() => setDraft((d) => d.filter((_, j) => j !== pi))}><Trash2 size={13} /> Remove</button>
            </div>
            <ol className="lf-steps">
              {p.steps.map((s, si) => (
                <li key={si} className="lf-row">
                  <span className="lf-step-n">{si + 1}</span>
                  <input className="lf-input lf-w-agent" aria-label={`Step ${si + 1} agent`} value={s.agent} onChange={(e) => updateStep(pi, si, { agent: e.target.value })} />
                  <select className="lf-input" aria-label={`Step ${si + 1} device`} value={s.device_hint ?? ""} onChange={(e) => updateStep(pi, si, { device_hint: (e.target.value || null) as Platform | null })}>
                    <option value="">any device</option>
                    <option value="windows">Windows</option>
                    <option value="macos">macOS</option>
                    <option value="ios">iOS</option>
                  </select>
                  <input className="lf-input lf-grow" aria-label={`Step ${si + 1} prompt`} placeholder="prompt" value={s.prompt} onChange={(e) => updateStep(pi, si, { prompt: e.target.value })} />
                  <button type="button" className="lf-icon-btn" aria-label={`Move step ${si + 1} up`} disabled={si === 0} onClick={() => patchPipeline(pi, (x) => {
                    const steps = [...x.steps];
                    if (si > 0) [steps[si - 1], steps[si]] = [steps[si], steps[si - 1]];
                    return { ...x, steps };
                  })}><ArrowUp size={14} /></button>
                  <button type="button" className="lf-icon-btn" aria-label={`Remove step ${si + 1}`} onClick={() => patchPipeline(pi, (x) => ({ ...x, steps: x.steps.filter((_, j) => j !== si) }))}><X size={14} /></button>
                </li>
              ))}
            </ol>
            <button type="button" className="lf-btn lf-btn-soft lf-btn-sm" onClick={() => patchPipeline(pi, (x) => ({ ...x, steps: [...x.steps, { agent: "hermes", device_hint: null, prompt: "", attach_previous: true }] }))}><Plus size={13} /> Add step</button>
            <div className="lf-row lf-run">
              <input className="lf-input lf-grow" aria-label="Run input" placeholder="Run input" value={input} onChange={(e) => setInput(e.target.value)} />
              <button type="button" className="lf-btn lf-btn-primary lf-btn-sm" onClick={() => void run(p.id)}><Play size={13} /> Run</button>
            </div>
          </div>
        ))}
      </div>
      {error && <p className="lf-error" role="alert">{error}</p>}
      <div className="lf-actions">
        <button type="button" className="lf-btn lf-btn-soft" onClick={addBlank}><Plus size={14} /> Add pipeline</button>
        <button type="button" className="lf-btn lf-btn-soft" onClick={addPreset}><Sparkles size={14} /> Preset: Codex → Hermes</button>
        <span className="lf-spacer" />
        <button type="button" className="lf-btn lf-btn-ghost" onClick={onClose}>Cancel</button>
        <button type="button" className="lf-btn lf-btn-primary" disabled={saving} onClick={save}>{saving ? "Saving…" : "Save"}</button>
      </div>
    </Modal>
  );
}
