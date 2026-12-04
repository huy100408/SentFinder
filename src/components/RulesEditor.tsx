import { useEffect, useState } from "react";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import { Modal } from "./Modal";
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

/** Rules editor rendered inside the shared spring Modal. `open` defaults to true (mount = open). */
export function RulesEditor({
  workspaceId,
  rules,
  onClose,
  open = true,
}: {
  workspaceId: string;
  rules: Rule[];
  onClose: () => void;
  open?: boolean;
}) {
  const [draft, setDraft] = useState<Rule[]>(rules);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (open) { setDraft(rules); setError(""); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  function patch(i: number, change: (r: Rule) => Rule) {
    setDraft((d) => d.map((r, j) => (j === i ? change(r) : r)));
  }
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
  async function save() {
    setSaving(true); setError("");
    try { await api.saveRules(workspaceId, draft); onClose(); }
    catch { setError("Could not save the rules. Try again."); }
    finally { setSaving(false); }
  }

  return (
    <Modal open={open} onClose={onClose} title="Rules" wide>
      <p className="lf-muted">IF trigger THEN action</p>
      {draft.length === 0 && <p className="lf-empty-line">No rules yet. Add one, or start from a preset.</p>}
      <div className="lf-cards">
        {draft.map((r, i) => (
          <div key={r.id} className="lf-card">
            <input className="lf-input lf-title-input" aria-label="Rule name" value={r.name} onChange={(e) => patch(i, (x) => ({ ...x, name: e.target.value }))} />
            <div className="lf-row">
              <span className="lf-kw">IF</span>
              <select className="lf-input" aria-label="Trigger" value={r.trigger.kind} onChange={(e) => patch(i, (x) => ({ ...x, trigger: { ...x.trigger, kind: e.target.value as TriggerKind } }))}>
                <option value="image_dropped">image dropped</option>
                <option value="message_posted">message posted</option>
                <option value="task_completed">task completed</option>
                <option value="mention">mention</option>
              </select>
              <select className="lf-input" aria-label="Platform" value={r.trigger.platform ?? ""} onChange={(e) => patch(i, (x) => ({ ...x, trigger: { ...x.trigger, platform: (e.target.value || null) as Platform | null } }))}>
                <option value="">any platform</option>
                <option value="windows">Windows</option>
                <option value="macos">macOS</option>
                <option value="ios">iOS</option>
              </select>
              <span className="lf-kw">THEN</span>
              <select className="lf-input" aria-label="Action" value={r.action.kind} onChange={(e) => patch(i, (x) => ({ ...x, action: { ...x.action, kind: e.target.value as RuleActionKind } }))}>
                <option value="forward_to_agent">forward to agent</option>
                <option value="assign_task">assign task</option>
                <option value="trigger_pipeline">trigger pipeline</option>
              </select>
              <input className="lf-input lf-w-agent" aria-label="Agent" placeholder="@agent" value={r.action.agent ?? ""} onChange={(e) => patch(i, (x) => ({ ...x, action: { ...x.action, agent: e.target.value || null } }))} />
              <input className="lf-input lf-grow" aria-label="Prompt" placeholder="prompt" value={r.action.prompt ?? ""} onChange={(e) => patch(i, (x) => ({ ...x, action: { ...x.action, prompt: e.target.value || null } }))} />
            </div>
            <button type="button" className="lf-danger-link" onClick={() => setDraft((d) => d.filter((_, j) => j !== i))}><Trash2 size={13} /> Remove</button>
          </div>
        ))}
      </div>
      {error && <p className="lf-error" role="alert">{error}</p>}
      <div className="lf-actions">
        <button type="button" className="lf-btn lf-btn-soft" onClick={addBlank}><Plus size={14} /> Add rule</button>
        <button type="button" className="lf-btn lf-btn-soft" onClick={addPreset}><Sparkles size={14} /> Preset: image → @hermes</button>
        <span className="lf-spacer" />
        <button type="button" className="lf-btn lf-btn-ghost" onClick={onClose}>Cancel</button>
        <button type="button" className="lf-btn lf-btn-primary" disabled={saving} onClick={save}>{saving ? "Saving…" : "Save"}</button>
      </div>
    </Modal>
  );
}
