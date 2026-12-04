export type ThemeName = "sky" | "midnight";

const KEY = "sf.theme";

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
  localStorage.setItem(KEY, theme);
  applyTheme(theme);
}

export function applyTheme(theme: ThemeName): void {
  document.documentElement.setAttribute("data-theme", theme);
}

export function toggleTheme(current: ThemeName): ThemeName {
  const next: ThemeName = current === "sky" ? "midnight" : "sky";
  saveTheme(next);
  return next;
}
