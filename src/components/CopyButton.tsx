import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, Copy, TriangleAlert } from "lucide-react";

export type CopyState = "idle" | "copied" | "failed";

async function writeClipboard(value: string) {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(value);
    return;
  }
  const input = document.createElement("textarea");
  input.value = value;
  input.style.cssText = "position:fixed;opacity:0;pointer-events:none";
  document.body.append(input);
  const active = document.activeElement;
  try {
    input.select();
    if (!document.execCommand("copy")) throw new Error("Copy unavailable");
  } finally {
    input.remove();
    if (active instanceof HTMLElement) active.focus();
  }
}

/** Clipboard copy with a transient "copied" / "failed" state (resets after ~1.7s). */
export function useCopy(value: string): { state: CopyState; copy: () => Promise<void> } {
  const [state, setState] = useState<CopyState>("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = useCallback(async () => {
    clearTimeout(timer.current);
    try {
      await writeClipboard(value);
      setState("copied");
    } catch {
      setState("failed");
    }
    timer.current = setTimeout(() => setState("idle"), 1700);
  }, [value]);
  return { state, copy };
}

export const COPY_TEXT: Record<CopyState, string> = { idle: "Copy", copied: "Copied ✓", failed: "Copy failed" };

/** Animated icon that morphs Copy → Check (or a warning) with a spring pop. */
export function CopyGlyph({ state, size = 14 }: { state: CopyState; size?: number }) {
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.span
        key={state}
        className="sf-copy-glyph"
        data-state={state}
        aria-hidden
        initial={{ opacity: 0, scale: 0.4, rotate: -30 }}
        animate={{ opacity: 1, scale: 1, rotate: 0 }}
        exit={{ opacity: 0, scale: 0.4 }}
        transition={{ type: "spring", stiffness: 520, damping: 24 }}
      >
        {state === "copied" ? <Check size={size} strokeWidth={2.6} /> : state === "failed" ? <TriangleAlert size={size} /> : <Copy size={size} />}
      </motion.span>
    </AnimatePresence>
  );
}

export function CopyButton({ value, label = "Copy", extraClass = "" }: { value: string; label?: string; extraClass?: string }) {
  const { state, copy } = useCopy(value);
  return (
    <button type="button" aria-label={label} data-state={state} className={`sf-btn sf-copy ${extraClass}`} disabled={!value} onClick={() => void copy()}>
      <CopyGlyph state={state} />
      <span aria-live="polite" className="sf-copy-text">
        <AnimatePresence mode="wait" initial={false}>
          <motion.span key={state} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }} transition={{ duration: 0.14 }}>
            {COPY_TEXT[state]}
          </motion.span>
        </AnimatePresence>
      </span>
    </button>
  );
}
