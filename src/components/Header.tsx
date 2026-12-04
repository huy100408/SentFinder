import { useState } from "react";
import { GitBranch, ListChecks, Moon, Radio, ShieldCheck, Sun } from "lucide-react";
import * as api from "../lib/api";
import { toggleTheme, type ThemeName } from "../lib/theme";
import type { WorkspaceFile, WorkspaceState } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

export type Panel = "rules" | "pipelines" | "finder" | "live" | null;

export function Header({ state, theme, setTheme, panel, onPanel, onSecurity, onError, thinking }: {
  state: WorkspaceState; theme: ThemeName; setTheme: (t: ThemeName) => void; panel: Panel; onPanel: (p: Panel) => void;
  onSecurity: (w: WorkspaceFile) => void; onError: (message: string, kind: "error") => void; thinking: boolean;
}) {
  const gate = state.workspace.security.safety_gate;
  const [saving, setSaving] = useState(false);
  return <header className="sf-header">
    <div className="sf-header-title"><p className="sf-kicker">Workspace overview</p><h1>{state.workspace.name}</h1></div>
    <nav className="sf-header-tools" aria-label="Workspace tools">
      <button className="sf-btn" aria-pressed={panel === "rules"} onClick={() => onPanel("rules")}><ListChecks size={15} /><span>Rules</span></button>
      <button className="sf-btn" aria-pressed={panel === "pipelines"} onClick={() => onPanel("pipelines")}><GitBranch size={15} /><span>Pipelines</span></button>
      <button className="sf-btn" aria-pressed={panel === "live"} onClick={() => onPanel("live")}><Radio size={15} /><span>Live screens</span></button>
      <button className="sf-btn" aria-pressed={gate} disabled={saving} onClick={async () => {
        setSaving(true);
        try { onSecurity(await api.setSecurity(state.summary.id, { safetyGate: !gate })); } catch { onError("Could not update the safety gate.", "error"); }
        finally { setSaving(false); }
      }}><ShieldCheck size={15} /><span>Safety gate</span></button>
      <ThemeToggleButton theme={theme} setTheme={setTheme} />
      <button className="sf-btn sf-finder-btn" aria-pressed={panel === "finder"} aria-keyshortcuts="Control+K Meta+K" onClick={() => onPanel("finder")} title="Lil Finder (Ctrl/⌘ K)"><LilFinderMascot className="h-6 w-6" waving={false} thinking={thinking} /><span>Lil Finder</span></button>
    </nav>
  </header>;
}

export function ThemeToggleButton({ theme, setTheme }: { theme: ThemeName; setTheme: (t: ThemeName) => void }) {
  return <button data-testid="theme-toggle" className="sf-btn sf-icon" aria-label="Night theme" aria-pressed={theme === "midnight"} title={theme === "sky" ? "Switch to night theme" : "Switch to day theme"} onClick={() => setTheme(toggleTheme(theme))}>
    {theme === "sky" ? <Sun size={16} /> : <Moon size={16} />}
  </button>;
}
