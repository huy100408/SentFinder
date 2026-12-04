import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";

export function CopyButton({ value, label = "Copy", extraClass = "" }: { value: string; label?: string; extraClass?: string }) {
  const [result, setResult] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  return <button type="button" aria-label={label} className={`sf-btn sf-copy ${extraClass}`} disabled={!value} onClick={async () => {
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
      setResult("Copied ✓");
    } catch { setResult("Copy failed"); }
    timer.current = setTimeout(() => setResult(""), 1700);
  }}><span aria-live="polite"><AnimatePresence mode="wait" initial={false}>
    <motion.span key={result} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}>{result || "Copy"}</motion.span>
  </AnimatePresence></span></button>;
}
