import type { ReactNode } from "react";
import { motion } from "motion/react";
import { X } from "lucide-react";
import { Modal as SharedModal } from "./Modal";

/** Friendly empty state: soft icon tile + short copy inside a dashed sky box. */
export function EmptyState({ icon, title, hint }: { icon: ReactNode; title: string; hint: string }) {
  return (
    <motion.div className="sf-empty" initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }}>
      <div className="sf-empty-icon" aria-hidden>{icon}</div>
      <div className="sf-empty-copy"><strong>{title}</strong><p>{hint}</p></div>
    </motion.div>
  );
}

export function SurfaceHeader({ title, subtitle, onClose }: { title: string; subtitle?: string; onClose: () => void }) {
  return (
    <header className="sf-panel-header">
      <div><h2>{title}</h2>{subtitle && <p>{subtitle}</p>}</div>
      <button type="button" className="sf-btn sf-icon" aria-label={`Close ${title}`} onClick={onClose}><X size={17} /></button>
    </header>
  );
}

/**
 * @deprecated Compatibility shim for callers that still mount `<Modal onClose>` conditionally.
 * Prefer `import { Modal } from "./Modal"` with an `open` prop (it animates out).
 */
export function Modal({ title, onClose, children, wide = false }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  return <SharedModal open title={title} onClose={onClose} wide={wide}>{children}</SharedModal>;
}
