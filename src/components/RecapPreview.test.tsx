import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { RecapPreview } from './RecapPreview';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const view = { preview_id: 'f'.repeat(64), sha256: 'f'.repeat(64), html: '<svg>recap</svg>', recap: { version: 1, title: 't', summary: 's', delivery_ids: ['d'], generated_ms: 1 }, warnings: ['Redaction is best effort'] };
const generate = async () => { fireEvent.click(screen.getByRole('button', { name: 'Generate preview' })); await screen.findByTitle('Recap preview'); };

test('options default off and are sent exactly as chosen', async () => {
  call.mockResolvedValue(view);
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  for (const b of screen.getAllByRole('checkbox')) expect((b as HTMLInputElement).checked).toBe(false);
  fireEvent.click(screen.getByLabelText('Agent names'));
  await generate();
  expect(call).toHaveBeenCalledWith('recap_preview', { workspaceId: 'ws', deliveryIds: ['d'], options: { include_agent_names: true, include_summary: false, include_commit: false, include_test_command: false, include_diff_stat: false } });
});

test('preview is a script-free sandboxed frame of the exact html; nothing is saved or shared automatically', async () => {
  call.mockResolvedValue(view);
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  await generate();
  const frame = screen.getByTitle('Recap preview') as HTMLIFrameElement;
  expect(frame.getAttribute('sandbox')).toBe('');
  expect(frame.getAttribute('srcdoc')).toBe(view.html);
  expect(call.mock.calls.map(c => c[0])).toEqual(['recap_preview']);
});

test('changing an option discards the frozen preview', async () => {
  call.mockResolvedValue(view);
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  await generate();
  fireEvent.click(screen.getByLabelText('Short commit id'));
  expect(screen.queryByTitle('Recap preview')).toBeNull();
});

test('save is explicit and reports cancel', async () => {
  call.mockImplementation(async (cmd) => cmd === 'recap_preview' ? view : null);
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  await generate();
  fireEvent.click(screen.getByRole('button', { name: 'Save to file…' }));
  expect(await screen.findByText('Save cancelled')).toBeTruthy();
  expect(call).toHaveBeenLastCalledWith('recap_export', { workspaceId: 'ws', previewId: view.preview_id });
});

test('share is disabled until the warning is acknowledged, then sends acknowledged=true', async () => {
  call.mockImplementation(async (cmd) => cmd === 'recap_preview' ? view : { id: 'e' });
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  await generate();
  const share = screen.getByRole('button', { name: 'Share to feed' }) as HTMLButtonElement;
  expect(share.disabled).toBe(true);
  fireEvent.click(screen.getByLabelText(/every workspace member will see/));
  fireEvent.click(share);
  expect(await screen.findByText('Shared to the workspace feed')).toBeTruthy();
  expect(call).toHaveBeenLastCalledWith('recap_share', { workspaceId: 'ws', previewId: view.preview_id, acknowledged: true });
});

test('a refused recap shows the backend reason and no preview', async () => {
  call.mockRejectedValue(new Error('Recap refused: output contains a token-like string.'));
  render(<RecapPreview workspaceId="ws" deliveryIds={['d']} />);
  fireEvent.click(screen.getByRole('button', { name: 'Generate preview' }));
  expect((await screen.findByRole('alert')).textContent).toContain('refused');
  expect(screen.queryByTitle('Recap preview')).toBeNull();
});
