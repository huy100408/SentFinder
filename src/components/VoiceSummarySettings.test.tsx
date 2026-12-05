import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { VoiceSummarySettingsPanel } from './VoiceSummarySettings';
import { LilFinderPanel } from './LilFinderPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const defaults = { run_enabled: false, run_agents: [], daily_enabled: false, daily_time: '18:00' };
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

test('selects agents and a local daily time without sending credentials', async () => {
  vi.stubGlobal('__TAURI_INTERNALS__', {});
  call.mockImplementation(async (cmd, args) => {
    if (cmd === 'get_llm_settings') return null;
    if (cmd === 'get_voice_summary_settings') return defaults;
    if (cmd === 'get_voice_settings') return { has_key: true };
    if (cmd === 'set_voice_summary_settings') return args?.settings;
    throw new Error(cmd);
  });
  render(<LilFinderPanel workspaceId="crew" agents={['builder', 'reviewer']} initialTab="settings" onClose={vi.fn()} onThinking={vi.fn()} notify={vi.fn()} />);
  fireEvent.click(await screen.findByLabelText('Speak when selected agents finish'));
  fireEvent.click(screen.getByLabelText('@reviewer'));
  fireEvent.click(screen.getByLabelText('Speak a daily summary'));
  fireEvent.change(screen.getByLabelText('Daily time (local)'), { target: { value: '16:45' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save voice summaries' }));
  await waitFor(() => expect(call).toHaveBeenCalledWith('set_voice_summary_settings', { workspaceId: 'crew', settings: { run_enabled: true, run_agents: ['reviewer'], daily_enabled: true, daily_time: '16:45' } }));
});

test('shows the missing Fish key rather than starting speech', async () => {
  call.mockImplementation(async (cmd) => cmd === 'get_voice_summary_settings' ? defaults : { has_key: false });
  render(<VoiceSummarySettingsPanel workspaceId="crew" agents={[]} />);
  expect(await screen.findByText('Add a Fish Audio key in Settings')).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Preview daily summary' }) as HTMLButtonElement).disabled).toBe(true);
  expect(call).not.toHaveBeenCalledWith('poll_voice_summary', expect.anything());
});
