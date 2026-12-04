export type ThemeName = "sky" | "midnight";

const KEY = "sf.theme";

export const THEME_LABEL: Record<ThemeName, string> = { sky: "Sky Cloud", midnight: "Midnight Finder" };

export function loadTheme(): ThemeName {
  try {
    const v = localStorage.getItem(KEY);
    if (v === "midnight" || v === "sky") return v;
  } catch {
    /* ignore */
  }
  return "sky";
}

export function saveTheme(theme: ThemeName): void {
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    /* Storage is optional. */
  }
  applyTheme(theme);
}

let fadeTimer: ReturnType<typeof setTimeout> | undefined;

export function applyTheme(theme: ThemeName): void {
  const root = document.documentElement;
  if (root.getAttribute("data-theme") === theme) return;
  // Crossfade colours when switching at runtime (not on first paint).
  if (root.hasAttribute("data-theme")) {
    root.classList.add("sf-theme-fade");
    clearTimeout(fadeTimer);
    fadeTimer = setTimeout(() => root.classList.remove("sf-theme-fade"), 360);
  }
  root.setAttribute("data-theme", theme);
}

export function toggleTheme(current: ThemeName): ThemeName {
  const next: ThemeName = current === "sky" ? "midnight" : "sky";
  saveTheme(next);
  return next;
}
