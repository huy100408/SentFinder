const HANDLE = /@([a-z0-9_-]+)/gi;

const BUILTIN = ["hermes", "codex", "claude", "all"];

export function parseMentions(text: string, known: string[]): string[] {
  const knownLower = new Set(known.map((k) => k.toLowerCase()));
  const out: string[] = [];
  const seen = new Set<string>();
  const re = new RegExp(HANDLE.source, "gi");
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    const handle = m[1].toLowerCase();
    if (handle === "all") {
      for (const k of known) {
        const key = k.toLowerCase();
        if (!seen.has(key) && key !== "all") {
          seen.add(key);
          out.push(key);
        }
      }
      continue;
    }
    if (!seen.has(handle) && (knownLower.has(handle) || BUILTIN.includes(handle))) {
      seen.add(handle);
      out.push(handle);
    }
  }
  return out;
}

export function mentionCandidates(
  query: string,
  workspaceAgents: string[],
): string[] {
  const q = query.toLowerCase().replace(/^@/, "");
  const pool = Array.from(new Set([...BUILTIN, ...workspaceAgents.map((a) => a.toLowerCase())]));
  return pool.filter((h) => h.includes(q)).sort((a, b) => Number(b.startsWith(q)) - Number(a.startsWith(q)) || Number(workspaceAgents.some((h) => h.toLowerCase() === b)) - Number(workspaceAgents.some((h) => h.toLowerCase() === a)));
}

export function extractPartialMention(text: string, caret: number): { start: number; query: string } | null {
  const before = text.slice(0, caret);
  const m = before.match(/@([a-z0-9_-]*)$/i);
  if (!m || m.index == null || (m.index > 0 && /[\w.@-]/.test(before[m.index - 1]))) return null;
  return { start: m.index, query: m[1] };
}

export function mentionParts(text: string) {
  return text.split(/(?<![\w.@-])(@[a-z0-9_-]+)/gi).map((value, i) => ({ value, mention: i % 2 === 1 }));
}

export function replaceMention(text: string, caret: number, handle: string) {
  const current = extractPartialMention(text, caret);
  if (!current) return null;
  const before = `${text.slice(0, current.start)}@${handle} `;
  return { text: before + text.slice(caret).replace(/^[a-z0-9_-]*[ \t]?/i, ""), caret: before.length };
}
