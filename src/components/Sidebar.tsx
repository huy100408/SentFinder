import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Bot, Check, ChevronDown, Compass, FolderPlus, LogIn, Monitor, Network } from "lucide-react";
import { CONNECTION_LABEL, type WorkspaceState, type WorkspaceSummary } from "../lib/types";
import { AgentAvatar, DeviceIcon } from "./AgentAvatar";
import { JoinCode } from "./JoinCode";
import { EmptyState, Modal } from "./Surfaces";
import { WorkspaceSetup } from "./WorkspaceSetup";

export function Sidebar({ state, workspaces, unread, onSwitch, onAdded }: {
  state: WorkspaceState; workspaces: WorkspaceSummary[]; unread: ReadonlySet<string>;
  onSwitch: (id: string) => void; onAdded: (summary: WorkspaceSummary) => Promise<void>;
}) {
  const [menu, setMenu] = useState(false);
  const [setup, setSetup] = useState<"create" | "join" | null>(null);
  const switcher = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menu) return;
    const close = (e: PointerEvent) => { if (!switcher.current?.contains(e.target as Node)) setMenu(false); };
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [menu]);
  const { summary, workspace, peers } = state;
  const devices = new Map([...workspace.devices, ...peers].map((d) => [d.id, d]));
  const connected = peers.filter((d) => d.connection !== "offline").length;
  return <aside className="sf-sidebar">
    <div className="sf-brand"><span className="sf-brand-mark"><Compass size={23} strokeWidth={1.5} /></span><div><strong>SentFinder</strong><p>Field station</p></div></div>
    <div className="sf-workspace" ref={switcher} onKeyDown={(e) => { if (e.key === "Escape" && menu) { e.stopPropagation(); setMenu(false); switcher.current?.querySelector("button")?.focus(); } }}>
      <h2 className="sf-label">Workspace</h2>
      <button className="sf-switch" type="button" aria-expanded={menu} aria-controls="sf-workspaces" onClick={() => setMenu(!menu)}>
        <span className="sf-workspace-mark">{summary.name.slice(0, 1).toUpperCase()}</span>
        <span className="sf-switch-name"><strong>{summary.name}</strong><small>{summary.role === "host" ? "Host" : "Member"}</small></span>
        {unread.size > 0 && <span className="sf-unread" aria-label="Unread workspace activity" />}<ChevronDown size={15} />
      </button>
      <AnimatePresence>{menu && <motion.div id="sf-workspaces" className="sf-switch-menu" initial={{ opacity: 0, y: -5 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }}>
        <div className="sf-switch-list">{workspaces.map((w, index) => <button key={w.id} type="button" className="sf-switch-option" aria-current={w.id === summary.id ? "true" : undefined} onClick={() => { setMenu(false); onSwitch(w.id); }}>
          <span><strong>{w.name}</strong><small>{w.role === "host" ? "Host" : "Member"}</small></span>
          {unread.has(w.id) && <i className="sf-unread" aria-label="Unread" />}{w.id === summary.id && <Check size={14} />}{index < 9 && <kbd>{/Mac/.test(navigator.platform) ? "⌘" : "Ctrl"}+{index + 1}</kbd>}
        </button>)}</div>
        <div className="sf-switch-actions"><button className="sf-btn" onClick={() => { setMenu(false); setSetup("create"); }}><FolderPlus size={15} /> Create workspace</button><button className="sf-btn" onClick={() => { setMenu(false); setSetup("join"); }}><LogIn size={15} /> Join workspace</button></div>
      </motion.div>}</AnimatePresence>
    </div>
    <div className="sf-roster">
      <section><h2 className="sf-label">Connected devices <span>{connected}</span></h2>
        {peers.length ? <ul className="sf-roster-list">{peers.map((d) => <li key={d.id}>
          <span className="sf-device-icon"><DeviceIcon platform={d.platform} /></span><span className="sf-roster-text"><strong>{d.name}</strong><small>{CONNECTION_LABEL[d.connection]}{d.ping_ms != null ? ` · ${d.ping_ms} ms` : ""}</small></span>{d.connection !== "offline" && <i className="sf-presence" aria-label="Online" />}
        </li>)}</ul> : <EmptyState icon={<Monitor size={16} />} title="No devices yet" hint="Use the join code on another device." />}
      </section>
      <section><h2 className="sf-label">Agents <span>{workspace.agents.length}</span></h2>
        {workspace.agents.length ? <ul className="sf-roster-list">{workspace.agents.map((a) => <li key={a.handle}>
          <AgentAvatar handle={a.handle} status={a.device_id && devices.get(a.device_id)?.connection === "offline" ? undefined : a.status} /><span className="sf-roster-text"><strong>@{a.handle}</strong><small>{(a.device_id && devices.get(a.device_id)?.name) || a.display_name || "Unassigned"} · {a.device_id && devices.get(a.device_id)?.connection === "offline" ? "Offline" : a.status.replaceAll("_", " ")}</small></span>
        </li>)}</ul> : <EmptyState icon={<Bot size={16} />} title="No agents yet" hint="Agents appear here once they register." />}
      </section>
    </div>
    <footer className="sf-rail-footer"><JoinCode key={summary.id} workspaceId={summary.id} code={summary.join_code} lanCode={summary.lan_code} /><p className="sf-mesh"><Network size={13} /> Workspace mesh <span className="sf-presence" data-offline={connected === 0} /></p></footer>
    <AnimatePresence>{setup && <Modal title={setup === "create" ? "Create workspace" : "Join workspace"} onClose={() => setSetup(null)}>
      <WorkspaceSetup mode={setup} onOpened={async (w) => { await onAdded(w); setSetup(null); }} />
    </Modal>}</AnimatePresence>
  </aside>;
}
