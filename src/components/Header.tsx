import { useState, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Activity, CalendarClock, ChartColumn, GitBranch, ListChecks, Moon, Radio, Settings2, Sun, Users } from "lucide-react";
import * as api from "../lib/api";
import { THEME_LABEL, toggleTheme, type ThemeName } from "../lib/theme";
import type { WorkspaceFile, WorkspaceState } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

export type Panel = "rules" | "pipelines" | "schedules" | "finder" | "live" | "activity" | "settings" | "statistics" | "crew" | null;

/** Shared across all panel pills so the active highlight glides between them. */
function PanelPill({ active, label, icon, onClick, keys, title, className = "", badge }: {
  active: boolean; label: string; icon: ReactNode; onClick: () => void; keys?: string; title?: string; className?: string; badge?: number;
}) {
  return (
    <button type="button" className={`sf-pill ${className}`} aria-pressed={active} aria-label={label} aria-keyshortcuts={keys} title={title ?? label} onClick={onClick}>
      {active && <motion.span layoutId="sf-pill-highlight" className="sf-pill-highlight" transition={{ type: "spring", stiffness: 520, damping: 38 }} />}
      <span className="sf-pill-icon" aria-hidden>{icon}</span>
      <span className="sf-pill-label">{label}</span>
      {!!badge && <span className="ac-pill-badge" data-testid="activity-badge" aria-label={`${badge} working`}>{badge}</span>}
    </button>
  );
}

export function Header({ state, theme, setTheme, panel, onPanel, onSecurity, onError, thinking, activeAgents = 0 }: {
  state: WorkspaceState; theme: ThemeName; setTheme: (t: ThemeName) => void; panel: Panel; onPanel: (p: Panel) => void;
  onSecurity: (w: WorkspaceFile) => void; onError: (message: string, kind: "error") => void; thinking: boolean;
  /** Agents currently waking/working (any device); shown as a pulsing badge on the Activity pill. */
  activeAgents?: number;
}) {
  const gate = state.workspace.security.safety_gate;
  const [saving, setSaving] = useState(false);
  return (
    <header className="sf-header">
      <h1 className="sf-header-title" title={state.workspace.name}>{state.workspace.name}</h1>
      <nav className="sf-header-tools" aria-label="Workspace tools">
        <PanelPill active={panel === "rules"} label="Rules" icon={<ListChecks size={15} />} onClick={() => onPanel("rules")} />
        <PanelPill active={panel === "pipelines"} label="Pipelines" icon={<GitBranch size={15} />} onClick={() => onPanel("pipelines")} />
        <PanelPill active={panel === "schedules"} label="Schedules" icon={<CalendarClock size={15} />} onClick={() => onPanel("schedules")} />
        <PanelPill active={panel === "crew"} label="Crew" icon={<Users size={15} />} onClick={() => onPanel("crew")} title="Crew: plan, inbox, connect" />
        <label className="sf-pill sf-gate" data-on={gate} data-busy={saving} title="Ask for approval before agents run risky actions">
          <span className="sf-pill-label">Safety Gate</span>
          <input type="checkbox" className="sf-switch-input" checked={gate} disabled={saving} aria-label="Safety Gate" onChange={async () => {
            setSaving(true);
            try { onSecurity(await api.setSecurity(state.summary.id, { safetyGate: !gate })); } catch { onError("Could not update the safety gate.", "error"); }
            finally { setSaving(false); }
          }} />
        </label>
        <PanelPill active={panel === "activity"} label="Activity" icon={<Activity size={15} />} onClick={() => onPanel("activity")} title="Agent activity" badge={activeAgents} className={activeAgents ? "ac-pill-live" : ""} />
        <PanelPill active={panel === "statistics"} label="Statistics" icon={<ChartColumn size={15} />} onClick={() => onPanel("statistics")} />
        <PanelPill active={panel === "live"} label="Live" icon={<Radio size={15} />} onClick={() => onPanel("live")} title="Live screens" />
        <PanelPill active={panel === "finder"} label="Lil Finder" className="sf-pill-finder" keys="Control+K Meta+K" title="Lil Finder (Ctrl/⌘ K)" onClick={() => onPanel("finder")}
          icon={<LilFinderMascot size={22} float={false} mood={thinking ? "working" : "idle"} />} />
        <ThemeToggleButton theme={theme} setTheme={setTheme} />
        <button type="button" className="sf-pill" aria-label="App settings" title="Settings" aria-pressed={panel === "settings"} onClick={() => onPanel("settings")}><Settings2 size={15} aria-hidden /></button>
      </nav>
    </header>
  );
}

export function ThemeToggleButton({ theme, setTheme }: { theme: ThemeName; setTheme: (t: ThemeName) => void }) {
  const night = theme === "midnight";
  return (
    <button type="button" data-testid="theme-toggle" className="sf-pill sf-theme-pill" aria-label={`Theme: ${THEME_LABEL[theme]}. Switch to ${THEME_LABEL[night ? "sky" : "midnight"]}`} title={night ? "Switch to Sky Cloud" : "Switch to Midnight Finder"} onClick={() => setTheme(toggleTheme(theme))}>
      <span className="sf-pill-icon" aria-hidden>
        <AnimatePresence mode="wait" initial={false}>
          <motion.span key={theme} style={{ display: "inline-flex" }} initial={{ opacity: 0, rotate: -80, scale: 0.5 }} animate={{ opacity: 1, rotate: 0, scale: 1 }} exit={{ opacity: 0, rotate: 80, scale: 0.5 }} transition={{ duration: 0.18 }}>
            {night ? <Moon size={15} /> : <Sun size={15} />}
          </motion.span>
        </AnimatePresence>
      </span>
      <span className="sf-pill-label sf-theme-label">
        <AnimatePresence mode="wait" initial={false}>
          <motion.span key={theme} initial={{ opacity: 0, y: 5 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -5 }} transition={{ duration: 0.14 }}>{THEME_LABEL[theme]}</motion.span>
        </AnimatePresence>
      </span>
    </button>
  );
}
