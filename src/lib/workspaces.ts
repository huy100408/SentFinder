export const LAST_WORKSPACE = "sf.lastWorkspace";
type Entry = { id: string };

export function initialWorkspace(list: readonly Entry[], last: string | null) {
  return list.find((w) => w.id === last)?.id ?? list[0]?.id;
}

export function shortcutWorkspace(key: { key: string; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean; shiftKey?: boolean }, list: readonly Entry[]) {
  if (!(key.ctrlKey || key.metaKey) || key.altKey || key.shiftKey || !/^[1-9]$/.test(key.key)) return;
  return list[Number(key.key) - 1]?.id;
}

export function workspaceUnread(current: ReadonlySet<string>, active: string | null, id: string, kind: "feed" | "open"): ReadonlySet<string> {
  if (kind === "feed") return id === active || current.has(id) ? current : new Set([...current, id]);
  if (!current.has(id)) return current;
  const next = new Set(current);
  next.delete(id);
  return next;
}
