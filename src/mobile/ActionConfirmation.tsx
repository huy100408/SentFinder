import { useId, useLayoutEffect, useRef } from "react";
import { motion } from "motion/react";
import { spring } from "./ui";

export function ActionConfirmation({ title, description, confirmLabel, onCancel, onConfirm }: {
  title: string;
  description: string;
  confirmLabel: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const label = useId();
  const detail = useId();
  const cancel = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => { cancel.current?.focus(); }, []);

  return <motion.div className="m-confirm" role="group" aria-labelledby={label} aria-describedby={detail}
    initial={{ opacity: 0, height: 0, marginTop: 0 }} animate={{ opacity: 1, height: "auto", marginTop: 12 }} transition={spring}
    onKeyDown={(event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onCancel();
      }
    }}>
    <strong id={label}>{title}</strong>
    <p id={detail}>{description}</p>
    <div className="m-actions">
      <button className="m-btn" type="button" ref={cancel} onClick={onCancel}>Cancel</button>
      <button className="m-btn m-primary" type="button" onClick={onConfirm}>{confirmLabel}</button>
    </div>
  </motion.div>;
}