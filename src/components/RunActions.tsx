import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  getRunLog, parseSharedRun, readSharedRun, runMarkdown, saveRunMarkdown, shareRun, STEP_LABELS,
  type ReplayTimeline, type RunSource,
} from "../lib/replay";
import { END_REASON_LABEL, formatElapsed } from "../lib/services";
import { Modal } from "./Modal";

type DialogState = { type: "replay"; timeline: ReplayTimeline } | { type: "share"; markdown: string };

export function RunActions({ workspaceId, agent, startedMs }: RunSource) {
  const source = { workspaceId, agent, startedMs };
  const [dialog, setDialog] = useState<DialogState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const active = useRef(false);

  async function perform(fallback: string, action: () => Promise<void>) {
    if (active.current) return;
    active.current = true;
    setBusy(true); setError(""); setStatus("");
    try { await action(); }
    catch (e) { setError(typeof e === "string" ? e : fallback); }
    finally { active.current = false; setBusy(false); }
  }

  function replay() {
    void perform("Could not read this run log.", async () => {
      const { record, steps } = await getRunLog(source);
      const result = record.end_reason ? END_REASON_LABEL[record.end_reason] : "Ended";
      setDialog({ type: "replay", timeline: { agent, startedMs: record.started_ms, summary: [result, record.summary].filter(Boolean).join(" — "), steps } });
    });
  }

  return <div className="rp-run-actions">
    <div className="rp-buttons">
      <button className="sf-btn" type="button" disabled={busy} onClick={replay}>Replay</button>
      <button className="sf-btn" type="button" disabled={busy} onClick={() => void perform("Could not copy the run replay.", async () => {
        await navigator.clipboard.writeText(await runMarkdown(source)); setStatus("Copied redacted Markdown.");
      })}>Copy as Markdown</button>
      <button className="sf-btn" type="button" disabled={busy} onClick={() => void perform("Could not save the run replay.", async () => {
        if (await saveRunMarkdown(source)) setStatus("Saved redacted Markdown.");
      })}>Save .md</button>
      <button className="sf-btn" type="button" disabled={busy} onClick={() => void perform("Could not prepare the replay for sharing.", async () => {
        setDialog({ type: "share", markdown: await runMarkdown(source) });
      })}>Share to workspace</button>
    </div>
    {status && <p role="status">{status}</p>}
    {!dialog && error && <p className="rp-error" role="alert">{error}</p>}
    <ReplayModal open={dialog?.type === "replay"} title={`Run replay — @${agent.replace(/^@/, "")}`} close={() => setDialog(null)}>
      {dialog?.type === "replay" && <Timeline timeline={dialog.timeline} />}
    </ReplayModal>
    <ReplayModal open={dialog?.type === "share"} title="Share run replay" close={() => { if (!active.current) { setDialog(null); setError(""); } }}>
      {dialog?.type === "share" && <div className="rp-viewer">
        <p>This exact Markdown will be visible to everyone in the workspace. Task text, commands, messages and raw output are omitted.</p>
        <pre className="rp-preview" aria-label="Markdown to share">{dialog.markdown}</pre>
        {error && <p className="rp-error" role="alert">{error}</p>}
        <button className="sf-btn sf-primary" type="button" disabled={busy} onClick={() => void perform("Could not share the run replay.", async () => {
          await shareRun(source, dialog.markdown); setDialog(null); setStatus("Shared run replay to the workspace.");
        })}>Confirm share</button>
      </div>}
    </ReplayModal>
  </div>;
}

export function SharedRunReplay({ workspaceId, attachmentId, close }: { workspaceId: string; attachmentId: string; close: () => void }) {
  const [timeline, setTimeline] = useState<ReplayTimeline | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    void readSharedRun(workspaceId, attachmentId).then(parseSharedRun).then((value) => {
      if (live) setTimeline(value);
    }).catch((e: unknown) => {
      if (live) setError(typeof e === "string" ? e : e instanceof Error ? e.message : "Could not open replay.");
    });
    return () => { live = false; };
  }, [workspaceId, attachmentId]);
  return <ReplayModal open title={timeline ? `Run replay — @${timeline.agent}` : "Run replay"} close={close}>
    {timeline ? <Timeline timeline={timeline} /> : error ? <p className="rp-error" role="alert">{error}</p> : <p role="status">Opening replay…</p>}
  </ReplayModal>;
}

function ReplayModal({ open, title, close, children }: { open: boolean; title: string; close: () => void; children: ReactNode }) {
  return <Modal open={open} wide title={title} onClose={close}>{children}</Modal>;
}

function Timeline({ timeline }: { timeline: ReplayTimeline }) {
  const { summary, startedMs, steps } = timeline;
  const [index, setIndex] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState(1);
  const last = steps.length - 1;
  const atEnd = index >= last;
  useEffect(() => {
    if (!playing || atEnd) return;
    const gap = steps[index + 1].ts - steps[index].ts;
    // Skip long idle periods and give equal-time steps a visible beat.
    const delay = Math.min(5000, Math.max(180, gap)) / speed;
    const timer = window.setTimeout(() => {
      setIndex(index + 1);
      if (index + 1 === last) setPlaying(false);
    }, delay);
    return () => window.clearTimeout(timer);
  }, [playing, atEnd, steps, index, speed, last]);

  return <div className="rp-viewer">
    {summary && <p className="rp-summary">{summary.replaceAll("**", "").replace(/^- /gm, "")}</p>}
    {!steps.length ? <p>No step log was recorded for this run.</p> : <>
      <div className="rp-buttons" aria-label="Replay controls">
        <button className="sf-btn" type="button" disabled={index === 0} onClick={() => { setPlaying(false); setIndex(index - 1); }}>Previous step</button>
        <button className="sf-btn sf-primary" type="button" disabled={last === 0} onClick={() => {
          if (playing) setPlaying(false);
          else { if (atEnd) setIndex(0); setPlaying(true); }
        }}>{playing ? "Pause" : atEnd ? "Play again" : "Play"}</button>
        <button className="sf-btn" type="button" disabled={atEnd} onClick={() => { setPlaying(false); setIndex(index + 1); }}>Next step</button>
        <label>Playback speed <select className="sf-btn" value={speed} onChange={(e) => setSpeed(Number(e.target.value))}>
          {[0.5, 1, 2, 4].map((rate) => <option value={rate} key={rate}>{rate}×</option>)}
        </select></label>
      </div>
      <p>Step {index + 1} of {steps.length} <small>· Pauses over 5 sec are shortened.</small></p>
      <ol className="rp-steps" aria-label="Run timeline">
        {steps.slice(0, index + 1).map((step, i) => <li key={i} aria-current={i === index ? "step" : undefined}>
          <span className="rp-time">+{formatElapsed(step.ts - startedMs)}</span> <strong>{STEP_LABELS[step.kind]}</strong>
          {step.title && <span> — <span>{step.title}</span></span>}
          {step.detail && step.detail !== step.title && <p>{step.detail}</p>}
        </li>)}
      </ol>
    </>}
  </div>;
}
