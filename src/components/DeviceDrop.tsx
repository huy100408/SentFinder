import { Clipboard, Paperclip, ShieldCheck } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import * as drop from "../lib/drop";
import { Modal } from "./Modal";
import "../styles/device-drop.css";

interface DeviceDropProps {
  workspaceId: string;
  localDeviceId: string;
  devices: readonly { id: string; name: string }[];
  agents: readonly string[];
  notify: (message: string, kind?: "ok" | "error") => void;
}

type View = "files" | "clipboard" | "settings";
const keyPattern = /^[0-9a-f]{64}$/;

/** Mount once (keyed by workspaceId), in the desktop main window only. */
export function DeviceDrop({ workspaceId, localDeviceId, devices, agents, notify }: DeviceDropProps) {
  const [view, setView] = useState<View | null>(null);
  const [settings, setSettings] = useState<drop.DropSettings | null>(null);
  const [key, setKey] = useState("");
  const [destination, setDestination] = useState("");
  const [agent, setAgent] = useState("");
  const [paths, setPaths] = useState<string[]>([]);
  const [plan, setPlan] = useState<drop.DropPlan | null>(null);
  const [planning, setPlanning] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [progress, setProgress] = useState<drop.DropProgress["progress"] | null>(null);
  const activeRequest = useRef<string | null>(null);
  const planEpoch = useRef(0);
  const live = useRef(true);
  const actions = useRef({} as { open: (view: View) => void; onDrop: (drop: drop.NativeDrop) => void });
  const verified = settings?.accept_from ?? [];
  const destinations = localDeviceId
    ? devices.filter((d) => d.id !== localDeviceId && keyPattern.test(d.id) && verified.includes(d.id)) : [];
  const canAdd = !!settings && !!localDeviceId && keyPattern.test(key.trim()) && key.trim() !== localDeviceId && !verified.includes(key.trim()) && verified.length < 64;
  const canSendFiles = !!plan && paths.length > 0 && !plan.refuse && (!plan.warn || confirmed) && agents.includes(agent) && !busy && !planning;
  const canSendClipboard = !busy && destinations.some((d) => d.id === destination);

  function open(next: View) {
    if (busy) return;
    setError("");
    if (view === next) return;
    planEpoch.current++;
    setAgent(""); setPaths([]); setPlan(null); setPlanning(false); setConfirmed(false); setProgress(null);
    setDestination(""); setKey(""); setSettings(null);
    setView(next);
  }

  function close() {
    if (busy) return;
    planEpoch.current++;
    setView(null);
  }

  async function prepare(nextPaths: string[]) {
    const epoch = ++planEpoch.current;
    setPaths(nextPaths); setPlan(null); setConfirmed(false); setError(""); setPlanning(true);
    try {
      const nextPlan = await drop.planDrop(nextPaths);
      if (epoch === planEpoch.current) setPlan(nextPlan);
    } catch (err) {
      if (epoch === planEpoch.current) setError(String(err));
    } finally {
      if (epoch === planEpoch.current) setPlanning(false);
    }
  }

  actions.current = { open, onDrop: (item) => {
    // Never replace settings or a clipboard confirmation by dropping behind a dialog.
    if (busy || (view && view !== "files")) return;
    open("files");
    setAgent(item.agent && agents.includes(item.agent) ? item.agent : "");
    void prepare(item.paths);
  } };

  useEffect(() => {
    live.current = true;
    const cleanup: (() => void)[] = [];
    let active = true;
    const register = (p: Promise<() => void>, name: string) => {
      void p.then((unlisten) => { if (active) cleanup.push(unlisten); else unlisten(); })
        .catch(() => { if (active) notify(`${name} unavailable. You can still use the handoff buttons.`, "error"); });
    };
    register(drop.listenNativeDrop((item) => { if (active) actions.current.onDrop(item); }), "File drag and drop");
    register(drop.listenClipboardPicker(() => { if (active) actions.current.open("clipboard"); }), "Clipboard shortcut");
    register(drop.listenClipboardReceived((event) => {
      if (active && event.workspace_id === workspaceId) notify(`Clipboard received from ${event.name}.`);
    }), "Clipboard receipt alerts");
    register(drop.listenDropProgress((event) => {
      if (active && event.workspace_id === workspaceId && activeRequest.current && event.request_id === activeRequest.current) {
        setProgress(event.progress);
      }
    }), "File preparation progress");
    return () => { active = false; live.current = false; ++planEpoch.current; cleanup.forEach((unlisten) => unlisten()); };
    // These native listeners follow the keyed workspace lifecycle, not the changing view.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workspaceId]);

  useEffect(() => {
    if (view !== "clipboard" && view !== "settings") return;
    let active = true;
    void drop.getDropSettings(workspaceId).then((value) => { if (active) setSettings(value); })
      .catch((err) => { if (active) setError(String(err)); });
    return () => { active = false; };
  }, [view, workspaceId]);

  async function pick(directory: boolean) {
    const begun = planEpoch.current;
    try {
      const nextPaths = await drop.chooseDropPaths(directory);
      if (nextPaths.length && begun === planEpoch.current) await prepare(nextPaths);
    } catch (err) {
      if (begun === planEpoch.current) setError(String(err));
    }
  }

  async function sendFiles() {
    if (!canSendFiles || activeRequest.current) return;
    const requestId = globalThis.crypto.randomUUID();
    activeRequest.current = requestId;
    setBusy(true); setProgress(null); setError("");
    try {
      await drop.sendFiles(workspaceId, agent, paths, confirmed, requestId);
      if (live.current) { setView(null); notify("Files queued for workspace sync. Wait for the receiving device’s delivery receipt."); }
    } catch (err) { if (live.current) setError(String(err)); }
    finally { activeRequest.current = null; if (live.current) setBusy(false); }
  }

  async function sendClipboard() {
    if (!canSendClipboard) return;
    setBusy(true); setError("");
    try {
      await drop.sendClipboard(workspaceId, destination);
      if (live.current) { setView(null); notify("Encrypted clipboard queued for the verified device."); }
    } catch (err) { if (live.current) setError(String(err)); }
    finally { if (live.current) setBusy(false); }
  }

  async function saveSettings() {
    if (busy || !settings || !settings.inbox_dir.trim() || ((settings.accept_clipboard || settings.accept_files) && !verified.length)) return;
    setBusy(true); setError("");
    try {
      await drop.setDropSettings(workspaceId, settings);
      if (live.current) { setView(null); notify("Settings saved on this device only."); }
    } catch (err) { if (live.current) setError(String(err)); }
    finally { if (live.current) setBusy(false); }
  }

  const titles = { files: "Send files to agent", clipboard: "Send clipboard to device", settings: "Device handoff settings" };
  return <>
    <div className="sf-device-drop-tools" role="group" aria-label="Device handoff">
      <button type="button" className="sf-btn sf-icon" title="Send files to agent" aria-label="Send files to agent" onClick={() => open("files")}><Paperclip size={16} aria-hidden /></button>
      <button type="button" className="sf-btn sf-icon" title="Send clipboard to device" aria-label="Send clipboard to device" onClick={() => open("clipboard")}><Clipboard size={16} aria-hidden /></button>
      <button type="button" className="sf-btn sf-icon" title="Device handoff settings" aria-label="Device handoff settings" onClick={() => open("settings")}><ShieldCheck size={16} aria-hidden /></button>
    </div>
    <Modal open={!!view} onClose={close} title={view ? titles[view] : "Device handoff"}>
      <div className="sf-device-drop-dialog">
        {view === "files" && <>
          <p>Drop files on an agent or the feed, or choose them here. Folders are zipped. Files are visible in the workspace; inbox copies require the receiver to opt in and trust this device. Limit: 4 GiB per drop, including archive overhead.</p>
          <label>Recipient agent
            <select value={agent} disabled={busy} onChange={(e) => setAgent(e.currentTarget.value)}>
              <option value="">Choose an agent</option>
              {agents.map((a) => <option key={a} value={a}>@{a.replace(/^@/, "")}</option>)}
            </select>
          </label>
          <div className="sf-device-drop-actions">
            <button type="button" className="sf-btn" disabled={busy || planning} onClick={() => void pick(false)}>Choose files</button>
            <button type="button" className="sf-btn" disabled={busy || planning} onClick={() => void pick(true)}>Choose a folder</button>
          </div>
          {planning && <p role="status">Checking file sizes…</p>}
          {plan && <>
            <ul aria-label="Selected files" className="sf-device-drop-list">{plan.items.map((item, i) => <li key={i}>
              <strong>{item.name}{item.is_dir ? " → ZIP" : ""}</strong><span>{item.error || formatSize(item.size)}</span>
            </li>)}</ul>
            <p>Total before packaging: <strong>{formatSize(plan.total_bytes)}</strong></p>
            {plan.refuse && <p role="alert" className="sf-device-drop-error">{plan.refuse}</p>}
            {plan.warn && <><p>{plan.warn}</p><label className="sf-device-drop-check"><input type="checkbox" disabled={busy} checked={confirmed} onChange={(e) => setConfirmed(e.currentTarget.checked)} /> I confirm this large drop</label></>}
          </>}
          {busy && <div className="sf-device-drop-progress" role="status">
            {progress ? <>
              <span>Preparing {progress.name}: {formatSize(progress.done)} of {formatSize(progress.total)}</span>
              <progress aria-label="Preparing files" value={progress.done} max={progress.total || 1} />
            </> : <span>Preparing files…</span>}
          </div>}
          <button type="button" className="sf-btn sf-primary" disabled={!canSendFiles} onClick={() => void sendFiles()}>Send files</button>
        </>}
        {view === "clipboard" && <>
          <p>Send the current system clipboard (text or image) encrypted to one verified device. Its clipboard is replaced only if it opted in and trusts this device. Unreceived clipboard items expire after two minutes. Limit: 10 MiB for the encrypted item.</p>
          {!settings && !error && <p role="status">Loading verified devices…</p>}
          {settings && <>
            {destinations.length ? <label>Verified destination
              <select value={destination} disabled={busy} onChange={(e) => setDestination(e.currentTarget.value)}>
                <option value="">Choose a verified device</option>
                {destinations.map((d) => <option key={d.id} value={d.id}>{d.name} · {d.id.slice(0, 10)}</option>)}
              </select>
            </label> : <p>No verified destinations in this workspace. Compare a device’s full key outside SentFinder and add it in handoff settings.</p>}
            {canSendClipboard && <code className="sf-device-drop-key">{destination}</code>}
            <div className="sf-device-drop-actions">
              <button type="button" className="sf-btn sf-primary" disabled={!canSendClipboard} onClick={() => void sendClipboard()}>{busy ? "Sending…" : "Send clipboard"}</button>
              <button type="button" className="sf-btn" disabled={busy} onClick={() => open("settings")}>Manage verified keys</button>
            </div>
          </>}
        </>}
        {view === "settings" && <>
          <p>Trust is local to this device and workspace. Membership and display names do not verify identity. Compare full keys in person or through a channel you already trust.</p>
          <div><strong>This device’s public key</strong><code className="sf-device-drop-key">{localDeviceId || "Unavailable"}</code></div>
          {!settings && !error && <p role="status">Loading receiving preferences…</p>}
          {settings && <fieldset className="sf-device-drop-settings" disabled={busy}>
            <legend>Receiving preferences</legend>
            <label className="sf-device-drop-check"><input type="checkbox" checked={settings.accept_clipboard} onChange={(e) => setSettings({ ...settings, accept_clipboard: e.currentTarget.checked })} /> Allow verified devices to replace this device’s clipboard</label>
            <label className="sf-device-drop-check"><input type="checkbox" checked={settings.accept_files} onChange={(e) => setSettings({ ...settings, accept_files: e.currentTarget.checked })} /> Automatically copy trusted drops into this device’s inbox</label>
            <label>Inbox folder (relative to the workspace)<input type="text" value={settings.inbox_dir} maxLength={160} onChange={(e) => setSettings({ ...settings, inbox_dir: e.currentTarget.value })} /></label>
            <label>Independently verified device key<input type="text" value={key} maxLength={64} spellCheck={false} autoComplete="off" onChange={(e) => setKey(e.currentTarget.value)} /></label>
            <button type="button" className="sf-btn" disabled={!canAdd} onClick={() => { setSettings({ ...settings, accept_from: [...verified, key.trim()] }); setKey(""); }}>Add verified key</button>
            {!!verified.length && <ul className="sf-device-drop-list" aria-label="Verified keys">{verified.map((id) => <li key={id}>
              <div><strong>{devices.find((d) => d.id === id)?.name ?? "Unlisted device"}</strong><code className="sf-device-drop-key">{id}</code></div>
              <button type="button" className="sf-btn" aria-label={`Remove verified key ${id}`} onClick={() => {
                const keys = verified.filter((k) => k !== id);
                setSettings({ ...settings, accept_from: keys, accept_clipboard: keys.length > 0 && settings.accept_clipboard, accept_files: keys.length > 0 && settings.accept_files });
              }}>Remove</button>
            </li>)}</ul>}
            {!verified.length && (settings.accept_clipboard || settings.accept_files) && <p>Add a verified key before enabling automatic receiving.</p>}
            <button type="button" className="sf-btn sf-primary" disabled={!settings.inbox_dir.trim() || ((!verified.length) && (settings.accept_clipboard || settings.accept_files))} onClick={() => void saveSettings()}>Save settings</button>
          </fieldset>}
        </>}
        {error && <p role="alert" className="sf-device-drop-error">{error}</p>}
      </div>
    </Modal>
  </>;
}

const formatSize = (bytes: number) => drop.formatDropSize(bytes);
