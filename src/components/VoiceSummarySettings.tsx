import { useEffect, useRef, useState } from 'react';
import { getVoiceSettings } from '../lib/api';
import { audioUrl, getVoiceSummarySettings, NO_FISH_KEY, pollVoiceSummary, setVoiceSummarySettings, type VoiceSummarySettings } from '../lib/voiceSummary';

export function VoiceSummarySettingsPanel({ workspaceId, agents }: { workspaceId: string; agents: string[] }) {
  const [settings, setSettings] = useState<VoiceSummarySettings | null>(null);
  const [hasKey, setHasKey] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [preview, setPreview] = useState<{ text: string; url: string | null } | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    let cancelled = false;
    void Promise.all([getVoiceSummarySettings(workspaceId), getVoiceSettings()]).then(([saved, fish]) => {
      if (!cancelled) { setSettings(saved); setHasKey(fish.has_key); }
    }).catch(() => { if (!cancelled) setError('Could not read voice summary settings.'); });
    return () => { cancelled = true; alive.current = false; };
  }, [workspaceId]);
  useEffect(() => {
    const url = preview?.url;
    return () => { if (url) URL.revokeObjectURL(url); };
  }, [preview]);

  async function save() {
    if (!settings) return;
    setBusy(true); setError(''); setStatus('');
    try { setSettings(await setVoiceSummarySettings(workspaceId, settings)); setStatus('Voice summary settings saved on this device.'); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  async function previewDaily() {
    setBusy(true); setError(''); setStatus(''); setPreview(null);
    try {
      const note = await pollVoiceSummary(workspaceId, true);
      if (!note || !alive.current) return;
      setPreview({ text: note.text, url: note.audio ? audioUrl(note.audio) : null });
      if (note.audio_error) setError(note.audio_error);
    } catch (e) { if (alive.current) setError(e instanceof Error ? e.message : String(e)); }
    finally { if (alive.current) setBusy(false); }
  }

  const handles = [...new Set([...agents.map((agent) => agent.toLowerCase()), ...(settings?.run_agents ?? [])])].sort();
  return <section className="lf-form sf-voice-summary" aria-label="Voice summaries">
    <h3>Voice summaries</h3>
    <p className="lf-note">While SentFinder is running, Lil Finder uses run step types or daily counts. If an AI model is configured, it gets only these summary facts. Fish Audio gets the finished summary, which is also posted as a note that never wakes agents.</p>
    {!!settings && !hasKey && <p className="lf-error">{NO_FISH_KEY}</p>}
    {settings && <>
      <label className="sf-voice-check"><input type="checkbox" checked={settings.run_enabled} disabled={busy} onChange={(e) => setSettings({ ...settings, run_enabled: e.target.checked })} />Speak when selected agents finish</label>
      {settings.run_enabled && <fieldset className="sf-voice-agents" disabled={busy}>
        <legend>Agents to summarize</legend>
        {!handles.length && <p className="lf-note">No agents yet.</p>}
        {handles.map((handle) => <label key={handle} className="sf-voice-check"><input type="checkbox" checked={settings.run_agents.includes(handle)} onChange={(e) => setSettings({ ...settings, run_agents: e.target.checked ? [...settings.run_agents, handle] : settings.run_agents.filter((a) => a !== handle) })} />@{handle}</label>)}
      </fieldset>}
      <label className="sf-voice-check"><input type="checkbox" checked={settings.daily_enabled} disabled={busy} onChange={(e) => setSettings({ ...settings, daily_enabled: e.target.checked })} />Speak a daily summary</label>
      {settings.daily_enabled && <label>Daily time (local)<input className="lf-input" type="time" disabled={busy} value={settings.daily_time} onChange={(e) => setSettings({ ...settings, daily_time: e.target.value })} /></label>}
      <div className="sf-template-actions">
        <button className="sf-btn sf-primary" type="button" disabled={busy || !settings.daily_time || (settings.run_enabled && !settings.run_agents.length)} onClick={() => void save()}>Save voice summaries</button>
        <button className="sf-btn" type="button" disabled={busy || !hasKey} onClick={() => void previewDaily()}>Preview daily summary</button>
      </div>
    </>}
    {preview && <div className="lf-note-card"><p>{preview.text}</p>{preview.url && <audio controls autoPlay src={preview.url} aria-label="Daily preview audio" />}</div>}
    {status && <p role="status" className="lf-note">{status}</p>}
    {error && <p role="alert" className="lf-error">{error}</p>}
  </section>;
}
