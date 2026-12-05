import { useState } from "react";
import { FolderPlus, LogIn } from "lucide-react";
import * as api from "../lib/api";
import { applyTemplate, type TemplateChoice, type TemplateReport } from "../lib/templates";
import type { WorkspaceSummary } from "../lib/types";
import { JoinedTemplateSetup, TemplatePicker, TemplateResults } from "./WorkspaceTemplates";

type SetupProps = { mode: "create" | "join"; onOpened: (workspace: WorkspaceSummary) => void | Promise<void> };

export function WorkspaceSetup(props: SetupProps) {
  return <WorkspaceSetupForm key={props.mode} {...props} />;
}

function WorkspaceSetupForm({ mode, onOpened }: SetupProps) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [choice, setChoice] = useState<TemplateChoice | null>(null);
  const [prepared, setPrepared] = useState<WorkspaceSummary | null>(null);
  const [report, setReport] = useState<TemplateReport | null>(null);
  const join = mode === "join";
  const tauri = api.isTauri();

  if (prepared) return <div className="sf-setup">
    {report && <TemplateResults report={report} />}
    {error && <p className="sf-error" role="alert">{error}</p>}
    {join || report ? <JoinedTemplateSetup workspaceId={prepared.id} onContinue={() => onOpened(prepared)} /> :
      <button type="button" className="sf-btn sf-primary" disabled={busy} onClick={async () => {
        setBusy(true);
        try { await onOpened(prepared); }
        catch { setError("Could not open the workspace. Try again."); }
        finally { setBusy(false); }
      }}>Open workspace</button>}
  </div>;

  return (
    <form className="sf-setup" onSubmit={async (e) => {
      e.preventDefault(); setError(""); setBusy(true);
      try {
        const path = await api.pickFolder();
        if (!path) return;
        const workspace = join ? await api.joinWorkspace(value.trim(), path) : await api.createWorkspace(path, value.trim() || choice?.name || undefined);
        if (choice && !join) {
          try { setReport(await applyTemplate(workspace.id, choice.json, "workspace")); }
          catch (e) { setError(`Workspace created, but template setup did not finish: ${String(e)}. You can reapply it from Settings → Templates.`); }
        }
        if (join || choice) setPrepared(workspace);
        else await onOpened(workspace);
      } catch (e) { setError(String(e)); }
      finally { setBusy(false); }
    }}>
      <label className="sf-field">
        <span className="sf-label">{join ? "Join code" : "Workspace name (optional)"}</span>
        <input className="sf-input" value={value} onChange={(e) => setValue(e.target.value)} placeholder={join ? "sf2-… · sf1:… · SF-1234" : "Defaults to the folder name"} disabled={busy} autoFocus />
      </label>
      {!join && tauri && <TemplatePicker choice={choice} onChoose={setChoice} disabled={busy} />}
      <button type="submit" className="sf-btn sf-primary" disabled={!tauri || busy || (join && !value.trim())}>
        {join ? <LogIn size={15} /> : <FolderPlus size={15} />} {busy ? "Opening…" : join ? "Choose folder and join" : choice ? "Choose folder and create from template" : "Choose folder and create"}
      </button>
      {error && <p className="sf-error" role="alert">{error}</p>}
    </form>
  );
}
