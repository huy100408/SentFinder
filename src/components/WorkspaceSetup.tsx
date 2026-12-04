import { useState } from "react";
import { FolderPlus, LogIn } from "lucide-react";
import * as api from "../lib/api";
import type { WorkspaceSummary } from "../lib/types";

export function WorkspaceSetup({ mode, onOpened }: { mode: "create" | "join"; onOpened: (workspace: WorkspaceSummary) => void | Promise<void> }) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const join = mode === "join";
  const tauri = api.isTauri();
  return (
    <form className="sf-setup" onSubmit={async (e) => {
      e.preventDefault(); setError(""); setBusy(true);
      try {
        const path = await api.pickFolder();
        if (path) await onOpened(join ? await api.joinWorkspace(value.trim(), path) : await api.createWorkspace(path, value.trim() || undefined));
      } catch (e) { setError(String(e)); }
      finally { setBusy(false); }
    }}>
      <label className="sf-field">
        <span className="sf-label">{join ? "Join code" : "Workspace name (optional)"}</span>
        <input className="sf-input" value={value} onChange={(e) => setValue(e.target.value)} placeholder={join ? "sf2-… · sf1:… · SF-1234" : "Defaults to the folder name"} disabled={busy} autoFocus />
      </label>
      <button className="sf-btn sf-primary" disabled={!tauri || busy || (join && !value.trim())}>
        {join ? <LogIn size={15} /> : <FolderPlus size={15} />} {busy ? "Opening…" : join ? "Choose folder and join" : "Choose folder and create"}
      </button>
      {error && <p className="sf-error" role="alert">{error}</p>}
    </form>
  );
}
