import { useEffect, useRef, useState, type CSSProperties } from "react";
import { LilFinderMascot, type MascotMood } from "./LilFinderMascot";
import { LilFinderCatchUp, type CatchUpInfo } from "./LilFinderCatchUp";
import { motion, useReducedMotion } from "motion/react";
import type { Agent, FeedEvent } from "../lib/types";

export interface LilFinderBuddyProps {
  onClick: () => void;
  /** The digest card / assistant is currently open. */
  active?: boolean;
  /** AI is thinking → working mood (sparkles). */
  thinking?: boolean;
  /** Any agent is working → working mood (sparkles). */
  working?: boolean;
  /** Triggers the excited bounce + tilt. */
  excited?: boolean;
  /** Small count dot for activity the user has not looked at yet. */
  unread?: number;
  /** Pin to the bottom-right corner (default true). */
  floating?: boolean;
  className?: string;
  label?: string;
}

/** Circular white glass badge holding the Lil Finder mascot. */
export function LilFinderBuddy({ onClick, active = false, thinking = false, working = false, excited = false, unread = 0, floating = true, className, label = "Lil Finder" }: LilFinderBuddyProps) {
  const reduce = useReducedMotion();
  const busy = working || thinking;
  const mood: MascotMood = excited ? "excited" : busy ? "working" : "idle";
  return (
    <motion.button
      type="button"
      className={`lf-badge ${floating ? "lf-badge-fixed" : ""} ${busy ? "lf-badge-busy" : ""} ${className ?? ""}`}
      onClick={onClick}
      aria-label={label}
      aria-pressed={active}
      title={label}
      whileHover={reduce ? undefined : { scale: 1.06 }}
      whileTap={reduce ? undefined : { scale: 0.94 }}
      initial={floating && !reduce ? { opacity: 0, scale: 0.6 } : false}
      animate={{ opacity: 1, scale: 1 }}
      transition={{ type: "spring", stiffness: 380, damping: 22 }}
    >
      <LilFinderMascot size={floating ? 52 : 40} mood={mood} />
      {unread > 0 && <span className="lf-badge-dot" aria-label={`${unread} new`}>{unread > 9 ? "9+" : unread}</span>}
    </motion.button>
  );
}

export interface LilFinderDockProps {
  workspaceId: string;
  /** Live feed events for the active workspace (used to detect new activity from others). */
  events?: FeedEvent[];
  agents?: Agent[];
  /** This device's id: events from it do not count as "new activity". */
  selfDeviceId?: string;
  /** Lil Finder AI is thinking (also shows the working mood). */
  thinking?: boolean;
  finderOpen?: boolean;
  /** Open the AI Lil Finder panel on the given tab. */
  onOpenFinder?: (tab: "chat" | "catchup") => void;
  onScrollToEvent: (id: string) => void;
}

/**
 * Bottom-right dock: glass badge + spring Catch-Up Digest card. Key it by workspace id.
 * Auto-opens the digest on mount (workspace join/reconnect) when there is something new.
 */
export function LilFinderDock({ workspaceId, events = [], agents = [], selfDeviceId, thinking, finderOpen, onOpenFinder, onScrollToEvent }: LilFinderDockProps) {
  const [open, setOpen] = useState(false);
  const [excited, setExcited] = useState(false);
  const [unread, setUnread] = useState(0);
  const seen = useRef<Set<string> | null>(null);
  const mountedAt = useRef(Date.now());
  const autoDone = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const working = agents.some((a) => a.status === "working");

  // Detect new feed events from other devices → excited bounce + unread dot.
  useEffect(() => {
    if (seen.current === null) {
      // Seed with whatever is already loaded; late initial loads arrive as a big batch and are ignored below.
      seen.current = new Set(events.map((e) => e.id));
      return;
    }
    const fresh = events.filter((e) => !seen.current!.has(e.id));
    if (!fresh.length) return;
    fresh.forEach((e) => seen.current!.add(e.id));
    const initialBurst = fresh.length > 5 || Date.now() - mountedAt.current < 1500;
    const others = fresh.filter((e) => !selfDeviceId || e.device_id !== selfDeviceId);
    if (initialBurst || !others.length) return;
    setExcited(true);
    if (!open) setUnread((n) => n + others.length);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setExcited(false), 1100);
  }, [events, selfDeviceId, open]);
  useEffect(() => () => clearTimeout(timer.current), []);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") setOpen(false); };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  function onLoaded(info: CatchUpInfo) {
    if (autoDone.current) return;
    autoDone.current = true;
    if (info.hasNew) {
      setOpen(true);
      setExcited(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setExcited(false), 1100);
    }
  }

  // Slide the dock left of the AI drawer (25rem wide) so it never covers the drawer's composer.
  const shift = (finderOpen ? { "--lf-dock-right": "26.5rem" } : {}) as CSSProperties;
  return (
    <div className="lf-dock" style={shift}>
      <LilFinderCatchUp
        workspaceId={workspaceId}
        open={open}
        onDock={() => setOpen(false)}
        onLoaded={onLoaded}
        onOpenFinder={onOpenFinder ? (tab) => { setOpen(false); onOpenFinder(tab); } : undefined}
        onScrollToEvent={(id) => { setOpen(false); onScrollToEvent(id); }}
      />
      <LilFinderBuddy
        onClick={() => { setOpen((o) => !o); setUnread(0); }}
        active={open || Boolean(finderOpen)}
        thinking={thinking}
        working={working}
        excited={excited}
        unread={open ? 0 : unread}
        label="Lil Finder catch-up"
      />
    </div>
  );
}
