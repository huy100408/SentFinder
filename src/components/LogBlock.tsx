import { useEffect, useRef, useState, type CSSProperties } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, ChevronDown, Copy, Terminal } from "lucide-react";
import { countErrorLines, isErrorLine, LOG_LABEL, type LogBlock as Block } from "../lib/logdetect";

export const COLLAPSED_LINES = 8;

/** Wrapping is enforced inline too, so no stylesheet order can ever bring back a horizontal scrollbar. */
export const PRE_WRAP_STYLE: CSSProperties = {
  whiteSpace: "pre-wrap",
  overflowWrap: "anywhere",
  wordBreak: "break-word",
  overflowX: "hidden",
};

function useCopy(value: string) {
  const [state, setState] = useState<"idle" | "ok" | "fail">("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  async function copy() {
    clearTimeout(timer.current);
    try {
      if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(value);
      else {
        const input = document.createElement("textarea");
        input.value = value;
        input.style.cssText = "position:fixed;opacity:0;pointer-events:none";
        document.body.append(input);
        const active = document.activeElement;
        try { input.select(); if (!document.execCommand("copy")) throw new Error("Copy unavailable"); }
        finally { input.remove(); if (active instanceof HTMLElement) active.focus(); }
      }
      setState("ok");
    } catch { setState("fail"); }
    timer.current = setTimeout(() => setState("idle"), 1700);
  }
  return { state, copy };
}

/** A line that is only a horizontal rule (box drawing, dashes, =, spaces, +|). */
export function isRuleLine(line: string): boolean {
  return line.trim().length >= 8 && /^[\s\u2500-\u257F\-=_+|:]+$/.test(line);
}

export function LogBlock({ block }: { block: Block }) {
  const [expanded, setExpanded] = useState(false);
  const { state, copy } = useCopy(block.text);
  const lines = block.text.split("\n");
  const long = lines.length > COLLAPSED_LINES;
  const errors = countErrorLines(block.text);
  const shown = long && !expanded ? lines.slice(0, COLLAPSED_LINES) : lines;
  const label = state === "ok" ? "Copied ✓" : state === "fail" ? "Copy failed" : "Copy";
  return <section className="fd-log" data-kind={block.kind} aria-label={LOG_LABEL[block.kind]}>
    <header className="fd-log-head">
      <Terminal size={14} aria-hidden />
      <strong>{block.language || LOG_LABEL[block.kind]}</strong>
      <span className="fd-log-count">{block.lines} {block.lines === 1 ? "line" : "lines"}</span>
      {errors > 0 && <span className="fd-log-errors">{errors} {errors === 1 ? "error" : "errors"}</span>}
      <button type="button" className="fd-log-copy" data-state={state} aria-label="Copy log block" disabled={!block.text} onClick={copy}>
        <AnimatePresence mode="wait" initial={false}>
          <motion.span key={state} aria-live="polite" initial={{ opacity: 0, y: 4, scale: 0.9 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: -4 }} transition={{ type: "spring", stiffness: 500, damping: 30 }}>
            {state === "ok" ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}{label}
          </motion.span>
        </AnimatePresence>
      </button>
    </header>
    <pre className="fd-log-pre" style={PRE_WRAP_STYLE} data-expanded={expanded} tabIndex={0}><code>{shown.map((line, i) => <span key={i} className={isErrorLine(line) ? "fd-log-line fd-log-error" : "fd-log-line"}><i aria-hidden>{i + 1}</i><span className={isRuleLine(line) ? "fd-log-text fd-log-rule" : "fd-log-text"}>{line || " "}</span></span>)}</code></pre>
    {long && <button type="button" className="fd-log-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <ChevronDown size={14} aria-hidden style={{ transition: "transform .25s var(--ease-spring)", transform: expanded ? "rotate(180deg)" : "none" }} />
      {expanded ? "Collapse" : `Show all ${block.lines} lines`}
    </button>}
  </section>;
}
