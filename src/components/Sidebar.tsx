import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Bot, Check, ChevronsUpDown, FolderPlus, LogIn, Monitor, Network, Settings2 } from "lucide-react";
import { CONNECTION_LABEL, type AgentActivity, type AutopilotStatus, type WorkspaceState, type WorkspaceSummary } from "../lib/types";
import { isActive, normalizeHandle, STATE_LABEL } from "../lib/services";
import { AutopilotSwitch } from "./AutopilotSettings";
import { AgentAvatar, DeviceIcon } from "./AgentAvatar";
import { JoinCode } from "./JoinCode";
import { LilFinderMascot } from "./LilFinderMascot";
import { Modal } from "./Modal";
import { EmptyState } from "./Surfaces";
import { WorkspaceSetup } from "./WorkspaceSetup";

const item = { initial: { opacity: 0, x: -8 }, animate: { opacity: 1, x: 0 }, exit: { opacity: 0, x: -8 } };
const roleLabel = (role: string) => (role === "host" ? "Host" : "Member");

export function Sidebar({ state, workspaces, unread, onSwitch, onAdded, activity = [], autopilots = [], onToggleAutopilot, onOpenAutopilot, onOpenActivity }: {
  state: WorkspaceState; workspaces: WorkspaceSummary[]; unread: ReadonlySet<string>;
  onSwitch: (id: string) => void; onAdded: (summary: WorkspaceSummary) => Promise<void>;
  /** Live agent activity (all devices) and this device's autopilot configs; all optional. */
  activity?: AgentActivity[]; autopilots?: AutopilotStatus[];
  onToggleAutopilot?: (handle: string, enabled: boolean) => Promise<void> | void;
  onOpenAutopilot?: () => void; onOpenActivity?: () => void;
}) {
  const [menu, setMenu] = useState(false);
  const [switching, setSwitching] = useState<string | null>(null);
  const [setup, setSetup] = useState<"create" | "join" | null>(null);
  const [setupTitle, setSetupTitle] = useState<"create" | "join">("create");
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
  const otherUnread = [...unread].some((id) => id !== summary.id);
  const openSetup = (mode: "create" | "join") => { setMenu(false); setSetupTitle(mode); setSetup(mode); };
  const mod = typeof navigator !== "undefined" && /Mac/.test(navigator.platform) ? "⌘" : "Ctrl";

  return (
    <aside className="sf-sidebar" aria-label="Workspace sidebar">
      <div className="sf-brand">
        <LilFinderMascot size={36} float={false} />
        <div className="sf-brand-text"><strong>SentFinder</strong><span>cozy agent mesh</span></div>
      </div>

      <div className="sf-block sf-workspace" ref={switcher} onKeyDown={(e) => { if (e.key === "Escape" && menu) { e.stopPropagation(); setMenu(false); switcher.current?.querySelector("button")?.focus(); } }}>
        <h2 className="sf-label" id="sf-ws-label">Workspace</h2>
        <button className="sf-switch" type="button" aria-labelledby="sf-ws-label sf-ws-current" aria-haspopup="true" aria-expanded={menu} aria-controls="sf-workspaces" onClick={() => setMenu(!menu)}>
          <span className="sf-workspace-mark" aria-hidden>{summary.name.slice(0, 1).toUpperCase()}</span>
          <span className="sf-switch-name" id="sf-ws-current"><strong>{summary.name}</strong><small>{roleLabel(summary.role)}</small></span>
          {otherUnread && <span className="sf-unread" aria-label="Unread workspace activity" />}
          <ChevronsUpDown size={15} aria-hidden />
        </button>
        <AnimatePresence>
          {menu && (
            <motion.div id="sf-workspaces" className="sf-switch-menu" initial={{ opacity: 0, y: -6, scale: 0.97 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: -4, scale: 0.98 }} transition={{ type: "spring", stiffness: 480, damping: 32 }}>
              <div className="sf-switch-list">
                {workspaces.map((w, index) => (
                  <button key={w.id} type="button" className="sf-switch-option" aria-current={w.id === summary.id ? "true" : undefined} onClick={() => { setMenu(false); onSwitch(w.id); }}>
                    <span className="sf-switch-option-name"><strong>{w.name}</strong><small>{roleLabel(w.role)}</small></span>
                    {unread.has(w.id) && <i className="sf-unread" aria-label="Unread" />}
                    {w.id === summary.id && <Check size={14} aria-hidden />}
                    {index < 9 && <kbd>{mod}+{index + 1}</kbd>}
                  </button>
                ))}
              </div>
              <div className="sf-switch-actions">
                <button type="button" className="sf-btn" onClick={() => openSetup("create")}><FolderPlus size={15} /> Create workspace</button>
                <button type="button" className="sf-btn" onClick={() => openSetup("join")}><LogIn size={15} /> Join workspace</button>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>

      <JoinCode key={summary.id} workspaceId={summary.id} code={summary.join_code} lanCode={summary.lan_code} />

      <div className="sf-roster">
        <section className="sf-block" aria-labelledby="sf-devices-label">
          <h2 className="sf-label" id="sf-devices-label">Connected devices <span className="sf-count">{connected}</span></h2>
          {peers.length ? (
            <ul className="sf-roster-list">
              <AnimatePresence initial={false}>
                {peers.map((d) => {
                  const online = d.connection !== "offline";
                  return (
                    <motion.li key={d.id} layout="position" {...item}>
                      <span className="sf-device-icon"><DeviceIcon platform={d.platform} /></span>
                      <span className="sf-roster-text"><strong>{d.name}</strong><small>{CONNECTION_LABEL[d.connection]}{d.ping_ms != null ? ` · ${d.ping_ms}ms` : ""}</small></span>
                      <i className={`sf-dot ${online ? "sf-dot-ok sf-dot-pulse" : "sf-dot-off"}`} aria-label={online ? "Online" : "Offline"} />
                    </motion.li>
                  );
                })}
              </AnimatePresence>
            </ul>
          ) : <EmptyState icon={<Monitor size={16} />} title="No devices yet" hint="Use the join code on another device." />}
        </section>

        <section className="sf-block" aria-labelledby="sf-agents-label">
          <h2 className="sf-label sf-label-row" id="sf-agents-label"><span>Active agents <span className="sf-count">{workspace.agents.length}</span></span>
            {onOpenAutopilot && <button type="button" className="ap-gear" aria-label="Autopilot settings" title="Autopilot settings" onClick={onOpenAutopilot}><Settings2 size={14} aria-hidden /></button>}
          </h2>
          {workspace.agents.length ? (
            <ul className="sf-roster-list">
              <AnimatePresence initial={false}>
                {workspace.agents.map((a) => {
                  const device = a.device_id ? devices.get(a.device_id) : undefined;
                  const offline = device?.connection === "offline";
                  const status = offline ? "offline" : a.status;
                  const key = normalizeHandle(a.handle);
                  const act = activity.find((x) => normalizeHandle(x.agent) === key);
                  const live = act && isActive(act);
                  const local = !!a.device_id && a.device_id === state.this_device_id;
                  const pilot = autopilots.find((x) => normalizeHandle(x.agent) === key);
                  return (
                    <motion.li key={a.handle} layout="position" {...item} data-live={live ? "true" : undefined} data-drop-agent={a.handle}>
                      <AgentAvatar handle={a.handle} />
                      <button type="button" className="sf-roster-text sf-roster-btn" disabled={!onOpenActivity} onClick={onOpenActivity} title={act?.summary || undefined}>
                        <strong>@{a.handle}</strong>
                        {live && act.summary
                          ? <small className="sf-roster-live">{act.summary}</small>
                          : <small>{device?.name || a.display_name || "Unassigned"} · {status.replaceAll("_", " ")}{act && !local && act.state !== "idle" ? ` · ${STATE_LABEL[act.state].toLowerCase()}` : ""}</small>}
                      </button>
                      {local && onToggleAutopilot
                        ? <AutopilotSwitch checked={!!pilot?.enabled} busy={switching === key} label={`Autopilot for @${a.handle}`}
                            onChange={async (next) => { setSwitching(key); try { await onToggleAutopilot(a.handle, next); } finally { setSwitching(null); } }} />
                        : live ? <i className="sf-dot sf-dot-sky sf-dot-pulse" aria-label="Working" />
                        : status === "working" ? <i className="sf-dot sf-dot-sky sf-dot-pulse" aria-label="Working" />
                        : status === "awaiting_approval" ? <i className="sf-dot sf-dot-warn sf-dot-pulse" aria-label="Awaiting approval" />
                        : status === "idle" ? <i className="sf-dot sf-dot-ok" aria-label="Idle" /> : null}
                    </motion.li>
                  );
                })}
              </AnimatePresence>
            </ul>
          ) : <EmptyState icon={<Bot size={16} />} title="No agents yet" hint="Agents appear here once they register." />}
        </section>
      </div>

      <footer className="sf-rail-footer"><Network size={13} aria-hidden /> Workspace mesh <i className={`sf-dot ${connected ? "sf-dot-ok sf-dot-pulse" : "sf-dot-off"}`} aria-hidden /> <span>{connected ? `${connected} online` : "waiting for peers"}</span></footer>

      <Modal open={!!setup} onClose={() => setSetup(null)} title={setupTitle === "create" ? "Create workspace" : "Join workspace"}>
        {setup && <WorkspaceSetup mode={setup} onOpened={async (w) => { await onAdded(w); setSetup(null); }} />}
      </Modal>
    </aside>
  );
}
