import { useState } from "react";
import * as api from "../lib/api";
import type { WorkspaceState, WorkspaceSummary } from "../lib/types";
import { CONNECTION_LABEL } from "../lib/types";
import { AgentAvatar, DeviceIcon } from "./AgentAvatar";
import { LilFinderMascot } from "./LilFinderMascot";

export function Sidebar({
  state,
  workspaces,
  onSwitch,
}: {
  state: WorkspaceState;
  workspaces: WorkspaceSummary[];
  onSwitch: (id: string) => void;
}) {
  const [copied, setCopied] = useState(false);
  const [qr, setQr] = useState<string | null>(null);

  const join = state.summary.join_code;

  return (
    <aside className="flex w-72 shrink-0 flex-col gap-4 border-r border-[var(--border)] bg-[var(--bg-elev)] p-4">
      <div className="flex items-center gap-2">
        <LilFinderMascot className="h-10 w-10" waving={false} />
        <div>
          <div className="text-sm font-semibold">SentFinder</div>
          <div className="text-xs text-[var(--muted)]">cozy agent mesh</div>
        </div>
      </div>

      <label className="text-xs text-[var(--muted)]">
        Workspace
        <select
          className="mt-1 w-full rounded-xl border border-[var(--border)] bg-[var(--bg)] px-2 py-1"
          value={state.summary.id}
          onChange={(e) => onSwitch(e.target.value)}
        >
          {workspaces.map((w) => (
            <option key={w.id} value={w.id}>
              {w.name}
            </option>
          ))}
        </select>
      </label>

      <div>
        <div className="text-xs text-[var(--muted)]">Universal Join Code</div>
        <button
          className="mt-1 w-full truncate rounded-full bg-[var(--bubble)] px-3 py-1 text-left text-xs disabled:opacity-60"
          disabled={!join}
          title={join || "Connecting to the P2P network…"}
          onClick={async () => {
            await navigator.clipboard.writeText(join);
            setCopied(true);
            setTimeout(() => setCopied(false), 1200);
          }}
        >
          {copied ? "Copied" : join || "Connecting to the P2P network…"}
        </button>
        <button
          className="mt-1 text-xs text-[var(--accent)] disabled:opacity-50"
          disabled={!join}
          onClick={async () => {
            try {
              setQr(await api.joinQrSvg(state.summary.id));
            } catch (e) {
              console.warn("QR unavailable", e);
            }
          }}
        >
          Show QR
        </button>
        <div className="mt-1 text-xs text-[var(--muted)]">LAN {state.summary.lan_code}</div>
      </div>

      {qr && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40" onClick={() => setQr(null)}>
          <div className="rounded-2xl bg-[var(--bg-elev)] p-4" dangerouslySetInnerHTML={{ __html: qr }} />
        </div>
      )}

      <section>
        <h3 className="text-xs font-semibold uppercase text-[var(--muted)]">Connected Devices</h3>
        <ul className="mt-2 space-y-2">
          {state.peers.map((d) => (
            <li key={d.id} className="flex items-center justify-between text-sm">
              <span className="flex items-center gap-2">
                <DeviceIcon platform={d.platform} />
                {d.name}
              </span>
              <span className="text-xs text-[var(--muted)]">
                {CONNECTION_LABEL[d.connection]}
                {d.ping_ms != null ? ` · ${d.ping_ms}ms` : ""}
              </span>
            </li>
          ))}
          {state.peers.length === 0 && (
            <li className="text-xs text-[var(--muted)]">No devices yet</li>
          )}
        </ul>
      </section>

      <section>
        <h3 className="text-xs font-semibold uppercase text-[var(--muted)]">Active Agents</h3>
        <ul className="mt-2 space-y-2">
          {state.workspace.agents.map((a) => (
            <li key={a.handle} className="flex items-center gap-2 text-sm">
              <AgentAvatar handle={a.handle} status={a.status} />
              @{a.handle}
            </li>
          ))}
          {state.workspace.agents.length === 0 && (
            <li className="text-xs text-[var(--muted)]">No agents yet</li>
          )}
        </ul>
      </section>
    </aside>
  );
}
