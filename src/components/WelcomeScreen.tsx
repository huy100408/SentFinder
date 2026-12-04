import { useState } from "react";
import { FolderPlus, LogIn } from "lucide-react";
import { motion } from "motion/react";
import { isTauri } from "../lib/api";
import type { WorkspaceSummary } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";
import { WorkspaceSetup } from "./WorkspaceSetup";

export function WelcomeScreen({ onOpened, loading, error }: { onOpened: (workspace: WorkspaceSummary) => void | Promise<void>; loading?: boolean; error?: string }) {
  const [mode, setMode] = useState<"create" | "join">("create");
  return (
    <main className="sf-welcome">
      <div className="sf-ambient" aria-hidden><i /><i /><i /></div>
      <motion.div className="sf-welcome-card" initial={{ opacity: 0, y: 16, scale: 0.97 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={{ type: "spring", stiffness: 260, damping: 26 }}>
        <div className="sf-welcome-mascot"><LilFinderMascot size={104} mood="excited" float /></div>
        <h1>SentFinder</h1>
        <p className="sf-welcome-copy">cozy agent mesh · one place for your devices, agents, and handoffs.</p>
        {error && <p className="sf-error" role="alert">{error}</p>}
        {loading ? <p role="status" className="sf-note">Opening your workspace…</p> : (
          <>
            {!isTauri() && <p className="sf-browser-note">Open in the SentFinder app to create or join a workspace.</p>}
            <div className="sf-segmented" role="group" aria-label="Workspace action">
              <button type="button" className="sf-segment" aria-pressed={mode === "create"} onClick={() => setMode("create")}>
                {mode === "create" && <motion.span layoutId="sf-welcome-seg" className="sf-segment-highlight" transition={{ type: "spring", stiffness: 520, damping: 38 }} />}
                <FolderPlus size={15} /> Create workspace
              </button>
              <button type="button" className="sf-segment" aria-pressed={mode === "join"} onClick={() => setMode("join")}>
                {mode === "join" && <motion.span layoutId="sf-welcome-seg" className="sf-segment-highlight" transition={{ type: "spring", stiffness: 520, damping: 38 }} />}
                <LogIn size={15} /> Join workspace
              </button>
            </div>
            <WorkspaceSetup key={mode} mode={mode} onOpened={onOpened} />
          </>
        )}
      </motion.div>
    </main>
  );
}
