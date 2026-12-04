export type LogKind = "log" | "trace" | "terminal" | "json" | "code";
export type LogBlock = { kind: LogKind; text: string; lines: number; language?: string };
export const LOG_LABEL: Record<LogKind, string> = { log: "Application log", trace: "Stack trace", terminal: "Terminal output", json: "JSON", code: "Code" };

export function stripAnsi(text: string) {
  return text.replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|(?:\x1b\[|\x9b)[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, "");
}

export function detectLog(input: string): LogBlock | null {
  const text = stripAnsi(input).replace(/\r\n?/g, "\n").trimEnd();
  if (!text.trim()) return null;
  const lines = text.split("\n");
  const hit = (re: RegExp) => lines.some((line) => re.test(line));
  const block = (kind: LogKind): LogBlock => ({ kind, text, lines: lines.length });
  if (/^\s*(?:\{|\[)/.test(text)) {
    try { if (JSON.parse(text) !== null) return block("json"); } catch { /* Not JSON. */ }
  }
  if (hit(/^\s*(?:Traceback \(most recent call last\):|at\s+[\w.$<>\[\] /-]+\s*\(?.+?:\d+(?::\d+)?\)?\s*$|\d+:\s+\S+::\S+)/)) return block("trace");
  if (hit(/^(?:[$%]\s+\S|[\w.-]+@[\w.-]+(?:[: ][^\r\n]*?)?[$%#](?:\s.*)?$|(?:PS )?[A-Z]:\\[^>]*>\s*\S|npm\s+(?:ERR|error|WARN|warn)\b!?|\s*(?:Compiling|Checking|Downloading)\s+\S+ v\d|\s*Finished\s+`?(?:dev|release|test)\b|>\s+(?:vite|tsc|npm|node)\b)/)) return block("terminal");
  if (input !== stripAnsi(input) || hit(/^\s*(?:\[?(?:ERROR|WARN|INFO|DEBUG|TRACE|FATAL)\]|(?:ERROR|WARN|INFO|DEBUG|TRACE|FATAL)\s*[:|]|(?:WARN|ERROR|FATAL)\s+[A-Za-z]|(?:INFO|DEBUG|TRACE)\s+[A-Z]|\[?\d{4}-\d\d-\d\d[T ]\d\d:\d\d|\[\d\d:\d\d:\d\d\])/)) return block("log");
  if (hit(/^\s*(?:(?:const|let|var)\s+[\w$]+\s*=|(?:async\s+)?(?:function|fn|def)\s+\w+\s*\(|import\s+.+\s+from\s+['"]|<\w+(?:\s[^>]*)?>.*<\/\w+>|#!\s*\/)/)) return block("code");
  return null;
}

export function fenceLog(block: LogBlock) {
  let length = 3;
  for (const m of block.text.matchAll(/`+/g)) length = Math.max(length, m[0].length + 1);
  const ticks = "`".repeat(length);
  return `${ticks}${block.language || block.kind}\n${block.text}\n${ticks}`;
}

export function splitLogBlocks(text: string): ({ text: string } | { block: LogBlock })[] {
  const parts: ({ text: string } | { block: LogBlock })[] = [];
  const fences = /^[ \t]{0,3}(`{3,}|~{3,})[ \t]*([^\n`~]*?)\s*\r?\n([\s\S]*?)^[ \t]{0,3}\1[ \t]*(?:\r?\n|$)/gm;
  let offset = 0;
  for (const m of text.matchAll(fences)) {
    if (m.index > offset) parts.push({ text: text.slice(offset, m.index) });
    const content = stripAnsi(m[3]).replace(/\r\n?/g, "\n").replace(/\n$/, "");
    const lang = m[2].trim().split(/\s+/)[0];
    const kind = Object.hasOwn(LOG_LABEL, lang) ? lang as LogKind : detectLog(content)?.kind ?? "code";
    parts.push({ block: { kind, text: content, lines: content ? content.split("\n").length : 0, ...(lang && lang !== kind ? { language: lang } : {}) } });
    offset = m.index + m[0].length;
  }
  if (offset && offset < text.length) parts.push({ text: text.slice(offset) });
  if (!offset) { const block = detectLog(text); return block ? [{ block }] : [{ text }]; }
  return parts;
}

export const isErrorLine = (line: string) => /\b(?:error|fatal|exception|panic|failed)\b/i.test(line);

export const countErrorLines = (text: string) => text.split("\n").filter(isErrorLine).length;
