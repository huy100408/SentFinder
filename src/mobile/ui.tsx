import type { ReactNode } from "react";
import { motion } from "motion/react";
import { CircleAlert, CircleCheck } from "lucide-react";

/** One spring for the whole companion, tuned to feel like UIKit's default. */
export const spring = { type: "spring", stiffness: 520, damping: 38, mass: 0.9 } as const;

export function Empty({ icon, title, text }: { icon: ReactNode; title: string; text: string }) {
  return <motion.div className="m-empty" initial={{ opacity: 0, scale: 0.96 }} animate={{ opacity: 1, scale: 1 }} transition={spring}>
    <span className="m-empty-ico" aria-hidden="true">{icon}</span>
    <strong>{title}</strong>
    <p>{text}</p>
  </motion.div>;
}

export function Notice({ children, ok, bad }: { children: ReactNode; ok?: boolean; bad?: boolean }) {
  return <motion.div className={`m-notice${ok ? " m-ok" : ""}${bad ? " m-bad" : ""}`}
    initial={{ opacity: 0, y: -6 }} animate={{ opacity: 1, y: 0 }} transition={spring}>
    {bad ? <CircleAlert size={17} aria-hidden="true" /> : <CircleCheck size={17} aria-hidden="true" />}
    <div>{typeof children === "string" && bad ? <span role="alert">{children}</span> : children}</div>
  </motion.div>;
}
