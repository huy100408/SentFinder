import { useId, useLayoutEffect, useRef } from "react";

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

  return <div className="sf-phone-confirm" role="group" aria-labelledby={label} aria-describedby={detail} onKeyDown={(event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      onCancel();
    }
  }}>
    <strong id={label}>{title}</strong>
    <p id={detail}>{description}</p>
    <div className="sf-phone-actions">
      <button className="sf-btn" type="button" ref={cancel} onClick={onCancel}>Cancel</button>
      <button className="sf-btn sf-primary" type="button" onClick={onConfirm}>{confirmLabel}</button>
    </div>
  </div>;
}
