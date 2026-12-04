import { useState } from "react";
import * as api from "../lib/api";
import type { Platform, Rule, RuleActionKind, TriggerKind } from "../lib/types";

const PRESET: Rule = {
  id: "preset-img-hermes",
  name: "Screenshot review",
  enabled: true,
  trigger: { kind: "image_dropped", platform: "windows", from_agent: null, contains: null },
  action: {
    kind: "forward_to_agent",
    agent: "hermes",
    prompt: "Review this UI screenshot for layout issues",
    pipeline_id: null,
  },
};

export function RulesEditor({
  workspaceId,
  rules,
  onClose,
}: {
  workspaceId: string;
  rules: Rule[];
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<Rule[]>(rules.length ? rules : []);

  function addPreset() {
    setDraft((d) => [...d, { ...PRESET, id: crypto.randomUUID() }]);
  }

  function addBlank() {
    setDraft((d) => [
      ...d,
      {
        id: crypto.randomUUID(),
        name: "New rule",
        enabled: true,
        trigger: { kind: "message_posted", platform: null, from_agent: null, contains: null },
        action: { kind: "forward_to_agent", agent: "hermes", prompt: "", pipeline_id: null },
      },
    ]);
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40">
      <div className="max-h-[80vh] w-[min(640px,92vw)] overflow-auto rounded-2xl bg-[var(--bg-elev)] p-6">
        <h2 className="text-lg font-semibold">Rules</h2>
        <p className="text-sm text-[var(--muted)]">IF trigger THEN action</p>
        <div className="mt-4 space-y-4">
          {draft.map((r, i) => (
            <div key={r.id} className="rounded-2xl border border-[var(--border)] p-3 text-sm">
              <input
                className="w-full bg-transparent font-medium"
                value={r.name}
                onChange={(e) => {
                  const n = [...draft];
                  n[i] = { ...r, name: e.target.value };
                  setDraft(n);
                }}
              />
              <div className="mt-2 flex flex-wrap gap-2">
                <span>IF</span>
                <select
                  value={r.trigger.kind}
                  onChange={(e) => {
                    const n = [...draft];
                    n[i] = { ...r, trigger: { ...r.trigger, kind: e.target.value as TriggerKind } };
                    setDraft(n);
                  }}
                >
                  <option value="image_dropped">image dropped</option>
                  <option value="message_posted">message posted</option>
                  <option value="task_completed">task completed</option>
                  <option value="mention">mention</option>
                </select>
                <select
                  value={r.trigger.platform ?? ""}
                  onChange={(e) => {
                    const n = [...draft];
                    n[i] = {
                      ...r,
                      trigger: { ...r.trigger, platform: (e.target.value || null) as Platform | null },
                    };
                    setDraft(n);
                  }}
                >
                  <option value="">any platform</option>
                  <option value="windows">Windows</option>
                  <option value="macos">macOS</option>
                  <option value="ios">iOS</option>
                </select>
                <span>THEN</span>
                <select
                  value={r.action.kind}
                  onChange={(e) => {
                    const n = [...draft];
                    n[i] = { ...r, action: { ...r.action, kind: e.target.value as RuleActionKind } };
                    setDraft(n);
                  }}
                >
                  <option value="forward_to_agent">forward to agent</option>
                  <option value="assign_task">assign task</option>
                  <option value="trigger_pipeline">trigger pipeline</option>
                </select>
                <input
                  placeholder="@agent"
                  value={r.action.agent ?? ""}
                  onChange={(e) => {
                    const n = [...draft];
                    n[i] = { ...r, action: { ...r.action, agent: e.target.value || null } };
                    setDraft(n);
                  }}
                />
                <input
                  className="min-w-48 flex-1"
                  placeholder="prompt"
                  value={r.action.prompt ?? ""}
                  onChange={(e) => {
                    const n = [...draft];
                    n[i] = { ...r, action: { ...r.action, prompt: e.target.value || null } };
                    setDraft(n);
                  }}
                />
              </div>
              <button className="mt-2 text-xs text-rose-500" onClick={() => setDraft(draft.filter((_, j) => j !== i))}>
                Remove
              </button>
            </div>
          ))}
        </div>
        <div className="mt-4 flex flex-wrap gap-2">
          <button className="rounded-full bg-[var(--bubble)] px-3 py-1" onClick={addBlank}>
            Add rule
          </button>
          <button className="rounded-full bg-[var(--bubble)] px-3 py-1" onClick={addPreset}>
            Preset: image → @hermes
          </button>
          <button
            className="rounded-full bg-[var(--accent)] px-4 py-1 text-white"
            onClick={async () => {
              await api.saveRules(workspaceId, draft);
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
