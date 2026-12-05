import { useEffect, useState } from "react";
import { awayStatus, discoverAgentClis, type AwayStatus, type CliCapability } from "../lib/phoneGates";
import { PairPhone } from "./PairPhone";

export interface ConnectWizardProps {
  workspaceId: string;
  devices: { id: string; name: string }[];
  onClose?: () => void;
}

const STEPS = ["Agents", "Phone", "Away"] as const;

/** Guided setup: detect agent CLIs, pair a phone, then show whether Away can be enabled (usually: not yet). */
export function ConnectWizard({ workspaceId, devices, onClose }: ConnectWizardProps) {
  const [step, setStep] = useState(0);
  const [clis, setClis] = useState<CliCapability[] | null>(null);
  const [away, setAway] = useState<AwayStatus | null>(null);
  const [paired, setPaired] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    setClis(null);
    discoverAgentClis(workspaceId).then(v => { if (live) setClis(v); }, e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [workspaceId]);
  useEffect(() => {
    if (step !== 2) return;
    let live = true;
    awayStatus(workspaceId).then(v => { if (live) setAway(v); }, e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [step, workspaceId, paired]);

  return <section className="sf-wizard" aria-label="Connect wizard">
    <h2>Connect agents and phone</h2>
    <p>Step {step + 1} of {STEPS.length}: {STEPS[step]}</p>
    {error && <p role="alert">{error}</p>}
    {step === 0 && <div>
      {!clis && <p role="status">Looking for agent CLIs…</p>}
      <ul>{clis?.map(c => <li key={c.id}>
        <strong>{c.id}</strong>: {c.found ? `found${c.version ? ` (${c.version})` : ""}` : "not found"}
        <br /><small>{c.reason}</small>
      </li>)}</ul>
    </div>}
    {step === 1 && <PairPhone workspaceId={workspaceId} devices={devices} onPaired={() => setPaired(true)} />}
    {step === 2 && <div>
      {!away && <p role="status">Checking Away…</p>}
      {away && <>
        <p>Away: <strong>{away.enabled ? "on" : away.supported ? "off" : "unavailable"}</strong></p>
        <p>{away.reason}</p>
        <p><small>Away approval is not an OS sandbox: an approved shell action and anything it starts run unmediated. Builds, tests and package scripts also need phone approval, because they run code from your workspace. The phone sees the exact action; actions that cannot be shown whole and unaltered are denied. The approval text is synced to workspace peers while pending and deleted once decided or timed out.</small></p>
      </>}
    </div>}
    <div>
      <button type="button" className="sf-btn" disabled={step === 0} onClick={() => setStep(step - 1)}>Back</button>
      {step < STEPS.length - 1
        ? <button type="button" className="sf-btn sf-primary" onClick={() => setStep(step + 1)}>Next</button>
        : <button type="button" className="sf-btn sf-primary" onClick={onClose}>Done</button>}
    </div>
  </section>;
}
