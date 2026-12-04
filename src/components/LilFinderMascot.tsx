import { motion, useReducedMotion } from "motion/react";

export type MascotMood = "idle" | "working" | "excited";

export interface LilFinderMascotProps {
  /** Pixel size of the (square) mascot. Defaults to 64 unless `className` sizes it. */
  size?: number;
  mood?: MascotMood;
  /** Continuous gentle breathing float (default true). */
  float?: boolean;
  className?: string;
  /** @deprecated use `mood="working"` */
  thinking?: boolean;
  /** @deprecated use `mood="excited"` */
  bouncing?: boolean;
  /** @deprecated use `float` */
  waving?: boolean;
}

const SPARKS = [
  { top: "2%", left: "6%", delay: 0, s: 0.9 },
  { top: "10%", left: "84%", delay: 0.45, s: 1 },
  { top: "58%", left: "-8%", delay: 0.9, s: 0.7 },
  { top: "74%", left: "92%", delay: 1.3, s: 0.8 },
];

function Star() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" width="100%" height="100%">
      <path d="M12 0c.9 6.5 3.5 9.1 12 12-8.5 2.9-11.1 5.5-12 12-.9-6.5-3.5-9.1-12-12C8.5 9.1 11.1 6.5 12 0z" fill="currentColor" />
    </svg>
  );
}

/** The 3D two-tone blue Lil Finder mascot (public/lil-finder.png) with mood-driven motion. */
export function LilFinderMascot({ size, mood: moodProp, float, className, thinking, bouncing, waving }: LilFinderMascotProps) {
  const reduce = useReducedMotion();
  const mood: MascotMood = moodProp ?? (bouncing ? "excited" : thinking ? "working" : "idle");
  const floating = float ?? waving ?? true;
  const dim = size ?? (className ? undefined : 64);
  const style = dim ? { width: dim, height: dim } : undefined;

  let animate: Record<string, number | number[]> = { y: 0, rotate: 0, scale: 1 };
  let transition: Record<string, unknown> = { type: "spring", stiffness: 260, damping: 18 };
  if (!reduce) {
    if (mood === "excited") {
      animate = { y: [0, -18, 0, -7, 0], rotate: [0, -12, 9, -4, 0], scale: [1, 1.14, 0.96, 1.05, 1] };
      transition = { duration: 0.95, ease: "easeOut", times: [0, 0.3, 0.55, 0.78, 1] };
    } else if (floating) {
      animate = { y: [0, mood === "working" ? -3 : -5, 0], rotate: 0, scale: 1 };
      transition = { y: { duration: mood === "working" ? 1.8 : 3.4, repeat: Infinity, ease: "easeInOut" } };
    }
  }

  return (
    <motion.span
      className={`lf-mascot ${className ?? ""}`}
      data-mood={mood}
      style={style}
      animate={animate}
      transition={transition}
      whileHover={reduce ? undefined : { y: -7, rotate: -8, scale: 1.1, transition: { type: "spring", stiffness: 420, damping: 12 } }}
    >
      <img src="/lil-finder.png" alt="Lil Finder" draggable={false} className="lf-mascot-img" />
      {mood === "working" &&
        SPARKS.map((sp, i) => (
          <motion.i
            key={i}
            className="lf-spark"
            data-testid="lf-spark"
            style={{ top: sp.top, left: sp.left, width: `${sp.s * 22}%`, height: `${sp.s * 22}%` }}
            initial={{ opacity: reduce ? 0.8 : 0, scale: reduce ? 1 : 0.3 }}
            animate={reduce ? { opacity: 0.8, scale: 1 } : { opacity: [0, 1, 0], scale: [0.3, 1, 0.3], rotate: [0, 45, 90] }}
            transition={reduce ? { duration: 0 } : { duration: 1.6, repeat: Infinity, delay: sp.delay, ease: "easeInOut" }}
          >
            <Star />
          </motion.i>
        ))}
    </motion.span>
  );
}
