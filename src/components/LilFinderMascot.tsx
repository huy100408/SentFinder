import { motion, useReducedMotion } from "motion/react";

export function LilFinderMascot({ className = "h-16 w-16", waving = true, bouncing = false, thinking = false }: { className?: string; waving?: boolean; bouncing?: boolean; thinking?: boolean }) {
  const reduce = useReducedMotion();
  return <motion.svg viewBox="0 0 72 72" role="img" aria-label={thinking ? "Lil Finder thinking" : "Lil Finder"} className={`sf-mascot ${className}`}
    initial={bouncing && !reduce ? { scale: 0.75 } : false}
    animate={reduce ? undefined : waving || thinking ? { scale: 1, y: [0, -3.5, 0] } : { scale: 1 }}
    transition={{ y: { duration: thinking ? 1.4 : 3.6, repeat: Infinity, ease: "easeInOut" }, scale: { type: "spring", stiffness: 270, damping: 17 } }}>
    <ellipse cx="36" cy="63" rx="20" ry="3" fill="currentColor" opacity=".12" />
    <path d="M18 55c0-10 8-17 18-17s18 7 18 17v4H18z" fill="#2d7561" />
    <path d="M24 60v-6m24 6v-6" stroke="#163c36" strokeWidth="4" strokeLinecap="round" />
    <path d="M36 19v-8" stroke="#35594d" strokeWidth="3" strokeLinecap="round" />
    <motion.circle cx="36" cy="9" r="4" fill="#f3ae68" animate={!reduce && thinking ? { opacity: [1, 0.35, 1] } : { opacity: 1 }} transition={{ duration: 0.65, repeat: thinking && !reduce ? Infinity : 0 }} />
    <rect x="10" y="20" width="52" height="31" rx="14" fill="#1a443a" />
    <rect x="13" y="18" width="46" height="31" rx="14" fill="#93c9ad" />
    <path d="M36 18h9a14 14 0 0 1 14 14v3a14 14 0 0 1-14 14h-9z" fill="#73b899" />
    <rect x="18" y="24" width="36" height="19" rx="8" fill="#ebf6dc" />
    <motion.g style={{ transformOrigin: "36px 33px" }} animate={!reduce && (waving || thinking) ? { scaleY: [1, 1, 0.12, 1, 1] } : undefined} transition={{ duration: 5.3, times: [0, 0.78, 0.8, 0.83, 1], repeat: Infinity }}>
      <path d={thinking ? "M25 33h7m8 0h7" : "M28 31v4m16-4v4"} stroke="#173f36" strokeWidth="2.8" strokeLinecap="round" />
    </motion.g>
    <path d={thinking ? "M34 38h4" : "M33 37q3 3 6 0"} stroke="#2b6554" strokeWidth="1.5" fill="none" strokeLinecap="round" />
    <path d="m36 51 4 3-4 5-4-5z" fill="#ffcb83" />
    {thinking && <path d="M57 12h8m-4-4v8" stroke="#f3ae68" strokeWidth="2" strokeLinecap="round" />}
  </motion.svg>;
}
