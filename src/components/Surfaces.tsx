import { useEffect, useId, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { motion } from "motion/react";
import { X } from "lucide-react";

export function EmptyState({ icon, title, hint }: { icon: ReactNode; title: string; hint: string }) {
  return <div className="sf-empty"><div className="sf-empty-icon" aria-hidden>{icon}</div><div><strong>{title}</strong><p>{hint}</p></div></div>;
}

export function SurfaceHeader({ title, subtitle, onClose }: { title: string; subtitle?: string; onClose: () => void }) {
  return <header className="sf-panel-header"><div><h2>{title}</h2>{subtitle && <p>{subtitle}</p>}</div><button type="button" className="sf-btn sf-icon" aria-label={`Close ${title}`} onClick={onClose}><X size={17} /></button></header>;
}

export function Modal({ title, onClose, children, wide = false }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  const heading = useId();
  const ref = useRef<HTMLDivElement>(null);
  const dismiss = useRef(onClose);
  dismiss.current = onClose;
  useEffect(() => {
    const previous = document.activeElement;
    ref.current?.focus();
    return () => { if (previous instanceof HTMLElement) previous.focus(); };
  }, []);
  return createPortal(<motion.div className="sf-scrim" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}>
    <motion.div ref={ref} role="dialog" aria-modal="true" aria-labelledby={heading} tabIndex={-1} className={`sf-modal ${wide ? "sf-modal-wide" : ""}`} initial={{ y: 12, scale: 0.98 }} animate={{ y: 0, scale: 1 }} onKeyDown={(e) => {
      if (e.key === "Escape") { e.stopPropagation(); dismiss.current(); }
      if (e.key !== "Tab") return;
      const items = Array.from(ref.current?.querySelectorAll<HTMLElement>("button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex='0']") ?? []);
      const first = items[0], last = items.at(-1);
      if (!first || !last) { e.preventDefault(); return; }
      if (e.shiftKey && (document.activeElement === first || document.activeElement === ref.current)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    }}>
      <header className="sf-panel-header"><h2 id={heading}>{title}</h2><button type="button" className="sf-btn sf-icon" onClick={onClose} aria-label={`Close ${title}`}><X size={17} /></button></header>
      <div className="sf-modal-body">{children}</div>
    </motion.div>
  </motion.div>, document.body);
}
