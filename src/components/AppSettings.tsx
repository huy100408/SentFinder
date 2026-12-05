import { useEffect, useState } from 'react';
import { X } from 'lucide-react';
import * as api from '../lib/api';
import { THEME_LABEL, type ThemeName } from '../lib/theme';
import { FinderModelSettings } from './FinderModelSettings';
import { ApprovalNotificationSettings } from './ApprovalNotifications';
import { VoiceButton } from './VoiceButton';
import { WorkspaceTemplateTools } from './WorkspaceTemplates';

const tabs = ['General', 'Appearance', 'Agents', 'Voice', 'Templates'] as const;
export function AppSettings({ workspaceId, theme, setTheme, openAgents, onClose, notify }: {
  workspaceId?: string;
  theme: ThemeName; setTheme: (theme: ThemeName) => void; openAgents: () => void;
  onClose: () => void; notify: (message: string) => void;
}) {
  const [tab, setTab] = useState<(typeof tabs)[number]>('General');
  return <aside className="lf-drawer sf-app-settings" aria-label="App settings">
    <header className="lf-drawer-head"><div className="min-w-0 flex-1"><h2>Settings</h2><p>SentFinder preferences</p></div>
      <button type="button" className="lf-icon-btn" aria-label="Close settings" onClick={onClose}><X size={17} /></button>
    </header>
    <nav className="lf-tabs flex-wrap" aria-label="Settings categories">
      {tabs.filter(name => name !== 'Templates' || workspaceId).map(name => <button className="lf-tab" key={name} type="button" aria-pressed={tab === name} onClick={() => setTab(name)}><span className="lf-tab-label">{name}</span></button>)}
    </nav>
    <div className="lf-drawer-scroll"><div className="lf-drawer-inner">
      {tab === 'General' && <><GeneralSettings notify={notify} /><ApprovalNotificationSettings /></>}
      {tab === 'Appearance' && <div className="lf-form"><p className="lf-note">Choose the color theme for this device.</p>
        {(['sky', 'midnight'] as const).map(value => <button key={value} type="button" className={`lf-btn ${theme === value ? 'lf-btn-primary' : ''}`} aria-pressed={theme === value} onClick={() => setTheme(value)}>{THEME_LABEL[value]}</button>)}
      </div>}
      {tab === 'Agents' && <div className="lf-form"><p className="lf-note">Configure local launch commands and which agents wake for new messages in this workspace.</p><button type="button" className="lf-btn lf-btn-primary" onClick={openAgents}>Manage autopilot</button></div>}
      {tab === 'Voice' && <VoiceSettings />}
      {tab === 'Templates' && workspaceId && <WorkspaceTemplateTools key={workspaceId} workspaceId={workspaceId} />}
    </div></div>
  </aside>;
}

function GeneralSettings({ notify }: { notify: (message: string) => void }) {
  const [settings, setSettings] = useState<Awaited<ReturnType<typeof api.getLlmSettings>> | null>(null);
  useEffect(() => { let ignore = false; void api.getLlmSettings().then(value => { if (!ignore) setSettings(value); }).catch(() => {}); return () => { ignore = true; }; }, []);
  return <><p className="lf-label">Lil Finder model</p><FinderModelSettings value={settings} onSaved={value => { setSettings(value); notify('AI settings saved.'); }} /></>;
}

function VoiceSettings() {
  const [value, setValue] = useState<api.VoiceSettings | null>(null);
  const [key, setKey] = useState('');
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState('');
  const [error, setError] = useState('');
  useEffect(() => { let ignore = false; void api.getVoiceSettings().then(v => { if (!ignore) setValue(v); }).catch(() => { if (!ignore) setError('Could not read Voice settings.'); }); return () => { ignore = true; }; }, []);
  async function save(next: string | null) {
    setSaving(true); setError(''); setStatus('');
    try { setValue(await api.setVoiceKey(next)); setKey(''); setStatus(next ? 'Key saved on this device.' : 'Saved key removed.'); }
    catch { setError('Could not update the Fish Audio key.'); }
    finally { setSaving(false); }
  }
  return <div className="lf-form">
    <h3>Fish Audio playback</h3>
    <p className="lf-note">Speak sends the selected reply text to Fish Audio. Automatic summaries are off unless enabled in Lil Finder → Settings. Keys are saved only on this device.</p>
    {value?.from_environment ? <p className="lf-note">Using the device’s FISH_API_KEY environment variable.</p> : <form className="lf-form" onSubmit={e => { e.preventDefault(); if (key.trim()) void save(key.trim()); }}>
      <label>Fish Audio API key<input className="lf-input" type="password" autoComplete="new-password" value={key} onChange={e => setKey(e.target.value)} placeholder={value?.has_key ? 'Key configured' : 'Enter a new key'} /></label>
      <button type="submit" className="lf-btn lf-btn-primary" disabled={saving || !key.trim()}>Save Fish Audio key</button>
    </form>}
    {value?.has_key && !value.from_environment && <button type="button" className="lf-btn" disabled={saving} onClick={() => void save(null)}>Remove saved key</button>}
    {value?.has_key && <VoiceButton text="Hi! I'm Lil Finder. Ready when you are!" generate={api.speakFinderReply} />}
    {status && <p role="status">{status}</p>}
    {error && <p className="lf-error" role="alert">{error}</p>}
    <h3>Offline dictation with Handy</h3>
    <p className="lf-note">Install Handy, download a transcription model, then focus the Lil Finder text box and use your Handy shortcut. Handy pastes an editable draft in the language you spoke. Review it before sending.</p>
    <p className="lf-note">Handy setup and downloads: <code>github.com/cjpais/Handy</code></p>
  </div>;
}
