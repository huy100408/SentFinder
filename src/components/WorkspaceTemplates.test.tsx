import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { AppSettings } from './AppSettings';
import { JoinedTemplateSetup } from './WorkspaceTemplates';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

function openTemplateSettings() {
  render(<AppSettings workspaceId="crew" theme="sky" setTheme={vi.fn()} openAgents={vi.fn()} onClose={vi.fn()} notify={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'Templates' }));
}

test('joining is opt-in and device setup displays the skipped or staged details', async () => {
  const finish = vi.fn();
  call.mockResolvedValue({ template: 'Crew', scope: 'device', warnings: [], items: [
    { kind: 'autopilot', name: '@builder', status: 'applied', detail: 'staged disabled' },
    { kind: 'autopilot', name: '@reviewer', status: 'skipped', detail: 'codex CLI not found' },
  ] });
  render(<JoinedTemplateSetup workspaceId="joined" onContinue={finish} />);
  expect(call).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: "Apply this workspace's setup to this device" }));
  expect(await screen.findByText('staged disabled')).toBeTruthy();
  expect(screen.getByText('codex CLI not found')).toBeTruthy();
  expect(call).toHaveBeenCalledTimes(1);
  expect(call).toHaveBeenCalledWith('apply_workspace_device_template', { workspaceId: 'joined' });
  fireEvent.click(screen.getByRole('button', { name: 'Open workspace' }));
  expect(finish).toHaveBeenCalledOnce();
});

test('selecting an imported file is only inspection until explicitly applied', async () => {
  call.mockImplementation(async (cmd) => {
    if (cmd === 'get_llm_settings') return null;
    if (cmd === 'inspect_template') return { name: 'Imported crew', description: '', counts: '2 agents', json: 'sanitized template data' };
    if (cmd === 'apply_template') return { template: 'Imported crew', scope: 'workspace', warnings: [], items: [] };
    throw new Error(cmd);
  });
  openTemplateSettings();
  const file = new File(['raw template data'], 'crew.sftemplate.json', { type: 'application/json' });
  Object.defineProperty(file, 'text', { value: async () => 'raw template data' });
  fireEvent.change(screen.getByLabelText('Import .sftemplate.json'), { target: { files: [file] } });
  expect(await screen.findByText('Imported crew')).toBeTruthy();
  expect(call.mock.calls.filter(([cmd]) => cmd !== 'get_llm_settings')).toEqual([['inspect_template', { json: 'raw template data' }]]);
  fireEvent.click(screen.getByRole('button', { name: 'Apply to workspace' }));
  await waitFor(() => expect(call).toHaveBeenCalledWith('apply_template', { workspaceId: 'crew', json: 'sanitized template data', scope: 'workspace' }));
});

test('desktop settings export targets the selected workspace and acknowledges the saved file', async () => {
  call.mockResolvedValue(true);
  openTemplateSettings();
  expect(call).not.toHaveBeenCalledWith('save_workspace_template', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Export template' }));
  expect(await screen.findByText('Workspace template saved.')).toBeTruthy();
  expect(call).toHaveBeenCalledWith('save_workspace_template', { workspaceId: 'crew' });
});
