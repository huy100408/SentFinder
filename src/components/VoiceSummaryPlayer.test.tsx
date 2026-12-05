import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { StrictMode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, expect, test, vi } from 'vitest';
import { VoiceSummaryPlayer } from './VoiceSummaryPlayer';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test('offers playable controls when the WebView blocks automatic speech', async () => {
  vi.stubGlobal('__TAURI_INTERNALS__', {});
  const revoke = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {});
  vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:fixture');
  const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockRejectedValue(new Error('NotAllowedError'));
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
  call.mockResolvedValueOnce({ kind: 'run', text: 'Builder finished.', audio: 'SUQz', audio_error: null });
  const notify = vi.fn();
  render(<StrictMode><VoiceSummaryPlayer workspaces={['scratch']} notify={notify} /></StrictMode>);
  await waitFor(() => expect(play).toHaveBeenCalledOnce());
  expect(call).toHaveBeenCalledWith('poll_voice_summary', { workspaceId: 'scratch', preview: false });
  expect(call).toHaveBeenCalledTimes(1);
  expect(await screen.findByText('Builder finished.')).toBeTruthy();
  expect((screen.getByLabelText('Lil Finder voice summary') as HTMLAudioElement).controls).toBe(true);
  await act(() => fireEvent.click(screen.getByRole('button', { name: 'Dismiss voice summary' })));
  expect(revoke).toHaveBeenCalledWith('blob:fixture');
  expect(notify).not.toHaveBeenCalled();
});
