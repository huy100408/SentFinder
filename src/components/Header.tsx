import { useState } from "react";
import * as api from "../lib/api";
import type { ThemeName } from "../lib/theme";
import { toggleTheme } from "../lib/theme";
import type { WorkspaceState } from "../lib/types";

export function Header({
  state,
  theme,
  setTheme,
  onOpenRules,
  onOpenPipelines,
}: {
  state: WorkspaceState;
  theme: ThemeName;
  setTheme: (t: ThemeName) => void;
  onOpenRules: () => void;
  onOpenPipelines: () => void;
}) {
  const gate = state.workspace.security.safety_gate;

  return (
    <header className="flex items-center justify-between border-b border-[var(--border)] px-6 py-3">
      <h1 className="text-lg font-semibold">{state.workspace.name}</h1>
      <div className="flex items-center gap-3 text-sm">
        <button
          className="rounded-full px-3 py-1 bg-[var(--bubble)]"
          onClick={onOpenRules}
        >
          Rules
        </button>
        <button className="rounded-full px-3 py-1 bg-[var(--bubble)]" onClick={onOpenPipelines}>
          Pipelines
        </button>
        <label className="flex items-center gap-2">
          Safety Gate
          <input
            type="checkbox"
            checked={gate}
            onChange={() =>
              api.setSecurity(state.summary.id, { safetyGate: !gate })
            }
          />
        </label>
        <button
          className="rounded-full px-3 py-1 bg-[var(--bubble)]"
          onClick={() => setTheme(toggleTheme(theme))}
        >
          {theme === "sky" ? "Sky Cloud" : "Midnight Finder"}
        </button>
      </div>
    </header>
  );
}

export function ThemeToggleButton({
  theme,
  setTheme,
}: {
  theme: ThemeName;
  setTheme: (t: ThemeName) => void;
}) {
  const [label, setLabel] = useState(theme);
  return (
    <button
      data-testid="theme-toggle"
      onClick={() => {
        const n = toggleTheme(theme);
        setTheme(n);
        setLabel(n);
      }}
    >
      {label === "sky" ? "Sky Cloud" : "Midnight Finder"}
    </button>
  );
}
