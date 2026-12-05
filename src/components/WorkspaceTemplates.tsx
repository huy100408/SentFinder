import { useEffect, useState } from 'react';
import { applyTemplate, applyWorkspaceDeviceTemplate, listTemplates, readTemplateFile, saveWorkspaceTemplate, type TemplateChoice, type TemplateReport } from '../lib/templates';

function message(error: unknown) { return error instanceof Error ? error.message : String(error); }

function ImportTemplateFile({ disabled, onRead }: { disabled: boolean; onRead: (choice: TemplateChoice | null, error?: string) => void }) {
  const [reading, setReading] = useState(false);
  return <label className="sf-field sf-template-file">
    <span>Import .sftemplate.json</span>
    <input className="sf-input" type="file" accept=".sftemplate.json,application/json" disabled={disabled || reading} onChange={async (e) => {
      const file = e.currentTarget.files?.[0];
      if (!file) return;
      e.currentTarget.value = '';
      setReading(true);
      onRead(null);
      try { onRead(await readTemplateFile(file)); }
      catch (error) { onRead(null, message(error)); }
      finally { setReading(false); }
    }} />
  </label>;
}

function ChoiceDetails({ choice }: { choice: TemplateChoice }) {
  return <div className="sf-template-choice">
    <strong>{choice.name}</strong><p>{choice.counts}</p>{choice.description && <p>{choice.description}</p>}
    <p>Rules and schedules start disabled. Handoff and budget settings can affect agents already running. This never starts autopilots or trusts devices.</p>
  </div>;
}

export function TemplatePicker({ choice, onChoose, disabled }: { choice: TemplateChoice | null; onChoose: (value: TemplateChoice | null) => void; disabled: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const [presets, setPresets] = useState<TemplateChoice[] | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    if (!expanded) return;
    let closed = false;
    void listTemplates().then((list) => { if (!closed) setPresets(list); }).catch((e) => { if (!closed) setError(message(e)); });
    return () => { closed = true; };
  }, [expanded]);
  return <div className="sf-template-section">
    <button className="sf-btn" type="button" disabled={disabled} aria-expanded={expanded} onClick={() => {
      if (expanded) onChoose(null);
      setExpanded(!expanded); setError('');
    }}>Start from template</button>
    {expanded && <>
      <label className="sf-field"><span>Built-in template</span><select className="sf-input" disabled={disabled || presets === null} value={presets?.findIndex((t) => t.json === choice?.json) ?? -1} onChange={(e) => { setError(''); onChoose(presets?.[Number(e.target.value)] ?? null); }}>
        <option value={-1}>No built-in template</option>
        {presets?.map((t, i) => <option key={t.name} value={i}>{t.name}</option>)}
      </select></label>
      <ImportTemplateFile disabled={disabled} onRead={(template, problem) => { onChoose(template); setError(problem ?? ''); }} />
      {choice && <ChoiceDetails choice={choice} />}
      {error && <p role="alert" className="sf-error">{error}</p>}
    </>}
  </div>;
}

export function TemplateResults({ report }: { report: TemplateReport }) {
  const applied = report.items.filter((item) => item.status === 'applied').length;
  const skipped = report.items.filter((item) => item.status === 'skipped').length;
  const hints = report.items.filter((item) => item.status === 'hint').length;
  return <section className="sf-template-result" aria-label="Template results">
    <p role="status"><strong>{report.scope === 'device' ? 'Device setup' : 'Workspace setup'}</strong> · {applied} applied · {skipped} skipped · {hints} hints</p>
    {report.warnings.map((warning, index) => <p key={index} className="sf-template-warning">{warning}</p>)}
    {report.items.length > 0 && <ul>{report.items.map((item, i) => <li key={i}>
      <strong>{item.name}</strong> <span>· {item.kind} · {item.status}</span><p>{item.detail}</p>
    </li>)}</ul>}
  </section>;
}

export function JoinedTemplateSetup({ workspaceId, onContinue }: { workspaceId: string; onContinue: () => void | Promise<void> }) {
  const [report, setReport] = useState<TemplateReport | null>(null);
  const [error, setError] = useState('');
  const [pending, setPending] = useState(false);
  async function apply() {
    setPending(true); setError('');
    try { setReport(await applyWorkspaceDeviceTemplate(workspaceId)); }
    catch (e) { setError(message(e)); }
    finally { setPending(false); }
  }
  return <section className="sf-template-section" aria-label="New workspace device setup">
    <p>Use the workspace’s setup to prepare the supported agents on this device. Autopilots stay off, and you can review controller trust separately.</p>
    <button className="sf-btn" type="button" disabled={pending} onClick={() => void apply()}>{pending ? 'Checking local setup…' : "Apply this workspace's setup to this device"}</button>
    {report && <TemplateResults report={report} />}
    {error && <p className="sf-error" role="alert">{error}</p>}
    <button className="sf-btn sf-primary" type="button" disabled={pending} onClick={async () => {
      setPending(true); setError('');
      try { await onContinue(); } catch { setError('Could not open the workspace. Try again.'); }
      finally { setPending(false); }
    }}>Open workspace</button>
  </section>;
}

export function WorkspaceTemplateTools({ workspaceId }: { workspaceId: string }) {
  const [choice, setChoice] = useState<TemplateChoice | null>(null);
  const [report, setReport] = useState<TemplateReport | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  async function run(action: () => Promise<void>) {
    setPending(true); setError(''); setStatus(''); setReport(null);
    try { await action(); } catch (e) { setError(message(e)); }
    finally { setPending(false); }
  }
  return <section className="lf-form sf-template-section" aria-label="Workspace templates">
    <h3>Workspace templates</h3>
    <p>Export shared setup without local commands or keys. Review the exported rules, pipeline prompts, and schedules before sharing.</p>
    <div className="sf-template-actions">
      <button className="sf-btn" type="button" disabled={pending} onClick={() => void run(async () => {
        if (await saveWorkspaceTemplate(workspaceId)) setStatus('Workspace template saved.');
      })}>Export template</button>
      <button className="sf-btn" type="button" disabled={pending} onClick={() => void run(async () => setReport(await applyWorkspaceDeviceTemplate(workspaceId)))}>Apply this workspace's setup to this device</button>
    </div>
    <ImportTemplateFile disabled={pending} onRead={(t, problem) => { setChoice(t); setReport(null); setError(problem ?? ''); }} />
    {choice && <><ChoiceDetails choice={choice} /><button className="sf-btn sf-primary" type="button" disabled={pending} onClick={() => void run(async () => setReport(await applyTemplate(workspaceId, choice.json, 'workspace')))}>Apply to workspace</button></>}
    {pending && <p role="status" className="lf-note">Working on workspace setup…</p>}
    {status && <p role="status" className="lf-note">{status}</p>}
    {error && <p role="alert" className="sf-error">{error}</p>}
    {report && <TemplateResults report={report} />}
  </section>;
}
