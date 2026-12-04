import { useState } from "react";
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

export function PipelineBuilder({
  workspaceId,
  pipelines,
  onClose,
}: {
  workspaceId: string;
  pipelines: Pipeline[];
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<Pipeline[]>(pipelines.length ? pipelines : []);
  const [input, setInput] = useState("");

  function addPreset() {
    setDraft((d) => [...d, { ...PRESET, id: crypto.randomUUID(), steps: PRESET.steps.map((s) => ({ ...s })) }]);
  }

  function addBlank() {
    setDraft((d) => [
      ...d,
      {
        id: crypto.randomUUID(),
        name: "New pipeline",
        steps: [{ agent: "hermes", device_hint: null, prompt: "", attach_previous: true }],
      },
    ]);
  }

  function updateStep(pi: number, si: number, patch: Partial<PipelineStep>) {
    const n = [...draft];
    const steps = [...n[pi].steps];
    steps[si] = { ...steps[si], ...patch };
    n[pi] = { ...n[pi], steps };
    setDraft(n);
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div className="max-h-[80vh] w-[min(680px,92vw)] overflow-auto rounded-2xl bg-[var(--bg-elev)] p-6">
        <h2 className="text-lg font-semibold">Pipelines</h2>
        {draft.map((p, pi) => (
          <div key={p.id} className="mt-4 rounded-2xl border border-[var(--border)] p-3">
            <input
              className="bg-transparent font-medium"
              value={p.name}
              onChange={(e) => {
                const n = [...draft];
                n[pi] = { ...p, name: e.target.value };
                setDraft(n);
              }}
            />
            <ol className="mt-2 space-y-2">
              {p.steps.map((s, si) => (
                <li key={si} className="flex flex-wrap items-center gap-2 text-sm">
                  <span>{si + 1}.</span>
                  <input
                    value={s.agent}
                    onChange={(e) => updateStep(pi, si, { agent: e.target.value })}
                    className="w-24 rounded border border-[var(--border)] px-1"
                  />
                  <select
                    value={s.device_hint ?? ""}
                    onChange={(e) =>
                      updateStep(pi, si, { device_hint: (e.target.value || null) as Platform | null })
                    }
                  >
                    <option value="">any device</option>
                    <option value="windows">Windows</option>
                    <option value="macos">macOS</option>
                    <option value="ios">iOS</option>
                  </select>
                  <input
                    className="flex-1 rounded border border-[var(--border)] px-1"
                    value={s.prompt}
                    onChange={(e) => updateStep(pi, si, { prompt: e.target.value })}
                  />
                  <button
                    onClick={() => {
                      const n = [...draft];
                      const steps = [...n[pi].steps];
                      if (si > 0) [steps[si - 1], steps[si]] = [steps[si], steps[si - 1]];
                      n[pi] = { ...n[pi], steps };
                      setDraft(n);
                    }}
                  >
                    ↑
                  </button>
                  <button
                    onClick={() => {
                      const n = [...draft];
                      n[pi] = { ...n[pi], steps: n[pi].steps.filter((_, j) => j !== si) };
                      setDraft(n);
                    }}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ol>
            <button
              className="mt-2 text-xs"
              onClick={() => {
                const n = [...draft];
                n[pi] = {
                  ...n[pi],
                  steps: [...n[pi].steps, { agent: "hermes", device_hint: null, prompt: "", attach_previous: true }],
                };
                setDraft(n);
              }}
            >
              Add step
            </button>
            <div className="mt-2 flex gap-2">
              <input
                className="flex-1 rounded border border-[var(--border)] px-2 text-sm"
                placeholder="Run input"
                value={input}
                onChange={(e) => setInput(e.target.value)}
              />
              <button
                className="rounded-full bg-[var(--accent)] px-3 py-1 text-sm text-white"
                onClick={() => api.triggerPipeline(workspaceId, p.id, input)}
              >
                Run
              </button>
            </div>
          </div>
        ))}
        <div className="mt-4 flex flex-wrap gap-2">
          <button className="rounded-full bg-[var(--bubble)] px-3 py-1" onClick={addBlank}>
            Add pipeline
          </button>
          <button className="rounded-full bg-[var(--bubble)] px-3 py-1" onClick={addPreset}>
            Preset: Codex → Hermes
          </button>
          <button
            className="rounded-full bg-[var(--accent)] px-4 py-1 text-white"
            onClick={async () => {
              await api.savePipelines(workspaceId, draft);
              onClose();
            }}
          >
            Save
          </button>
          <button onClick={onClose}>Cancel</button>
        </div>
      </div>
    </div>
  );
}
