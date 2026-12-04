import { useState } from "react";
import { Compass, FolderPlus, LogIn } from "lucide-react";
import { motion } from "motion/react";
import { isTauri } from "../lib/api";
import type { WorkspaceSummary } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";
import { WorkspaceSetup } from "./WorkspaceSetup";

export function WelcomeScreen({ onOpened, loading, error }: { onOpened: (workspace: WorkspaceSummary) => void | Promise<void>; loading?: boolean; error?: string }) {
  const [mode, setMode] = useState<"create" | "join">("create");
  return <main className="sf-welcome sf-ambient">
    <motion.div className="sf-welcome-card" initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }}>
      <div className="sf-welcome-crest"><Compass size={106} strokeWidth={0.5} aria-hidden /><LilFinderMascot className="h-20 w-20" /></div>
      <p className="sf-kicker">SentFinder / Field station</p><h1>Meet the crew.</h1>
      <p className="sf-welcome-copy">One place for your devices, agents, and handoffs.</p>
      {error && <p className="sf-error" role="alert">{error}</p>}
      {loading ? <p role="status" className="sf-note">Opening your workspace…</p> : <>
        {!isTauri() && <p className="sf-browser-note">Open in the SentFinder app to create or join a workspace.</p>}
        <div className="sf-welcome-tabs"><button className="sf-btn" aria-pressed={mode === "create"} onClick={() => setMode("create")}><FolderPlus size={15} /> Create workspace</button><button className="sf-btn" aria-pressed={mode === "join"} onClick={() => setMode("join")}><LogIn size={15} /> Join workspace</button></div>
        <WorkspaceSetup key={mode} mode={mode} onOpened={onOpened} />
      </>}
    </motion.div>
  </main>;
}
