import { useState } from "react";
import { Modal } from "./Modal";
import { GoalPlan } from "./GoalPlan";
import { CrewRecipes } from "./CrewRecipes";
import { TaskRuns } from "./TaskRuns";
import { DeliveryInbox } from "./DeliveryInbox";
import { ConnectWizard } from "./ConnectWizard";
import { PairPhone } from "./PairPhone";
import type { PlanV1 } from "../lib/plans";
import "../styles/crewhub.css";

const TABS = [["plan", "Plan"], ["runs", "Runs"], ["inbox", "Inbox"], ["connect", "Connect"]] as const;
type Tab = (typeof TABS)[number][0];

/** Desktop Crew hub: plan work, review finished deliveries (+recap), connect agents and phones. */
export function CrewHub({ workspaceId, devices, open, onClose }: {
  workspaceId: string; devices: { id: string; name: string }[]; open: boolean; onClose: () => void;
}) {
  const [tab, setTab] = useState<Tab>("plan");
  const [draft, setDraft] = useState<{ plan: PlanV1; n: number } | null>(null);
  return (
    <Modal open={open} onClose={onClose} title="Crew" wide>
      <div className="ch-hub">
        <div className="ch-tabs" role="tablist" aria-label="Crew sections">
          {TABS.map(([id, label]) => (
            <button key={id} type="button" role="tab" id={`ch-tab-${id}`} aria-selected={tab === id} aria-controls={`ch-panel-${id}`} className="ch-tab" onClick={() => setTab(id)}>{label}</button>
          ))}
        </div>
        <div className="ch-content" role="tabpanel" id={`ch-panel-${tab}`} aria-labelledby={`ch-tab-${tab}`}>
          {tab === "plan" && <>
            <CrewRecipes workspaceId={workspaceId} onDraft={(plan) => setDraft((d) => ({ plan, n: (d?.n ?? 0) + 1 }))} />
            <GoalPlan key={draft?.n ?? 0} workspaceId={workspaceId} initialPlan={draft?.plan ?? null} />
          </>}
          {tab === "runs" && <TaskRuns workspaceId={workspaceId} />}
          {tab === "inbox" && <DeliveryInbox workspaceId={workspaceId} />}
          {tab === "connect" && <>
            <ConnectWizard workspaceId={workspaceId} devices={devices} />
            <PairPhone workspaceId={workspaceId} devices={devices} />
          </>}
        </div>
      </div>
    </Modal>
  );
}
