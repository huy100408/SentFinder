import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { WorkspaceSetup } from './WorkspaceSetup';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const call = vi.mocked(invoke);
const choice = { name: 'Review pipeline', description: '', counts: '2 agents', json: 'safe template' };
const report = { template: choice.name, scope: 'workspace', warnings: [], items: [{ kind: 'agent', name: 'reviewer', status: 'applied', detail: 'added to the workspace' }] };
beforeEach(() => {
  vi.stubGlobal('__TAURI_INTERNALS__', {});
  vi.mocked(open).mockResolvedValue('fixture-folder');
});
afterEach(() => { cleanup(); vi.resetAllMocks(); vi.unstubAllGlobals(); });

test('creation applies selected workspace data, but never applies device setup on its own', async () => {
  const onOpened = vi.fn();
  call.mockImplementation(async (cmd) => {
    if (cmd === 'list_templates') return [choice];
    if (cmd === 'create_workspace') return { id: 'created' };
    if (cmd === 'apply_template') return report;
    throw new Error(cmd);
  });
  render(<WorkspaceSetup mode="create" onOpened={onOpened} />);
  fireEvent.click(screen.getByRole('button', { name: 'Start from template' }));
  await screen.findByRole('option', { name: choice.name });
  fireEvent.change(screen.getByLabelText('Built-in template'), { target: { value: '0' } });
  expect(call.mock.calls.map(([cmd]) => cmd)).toEqual(['list_templates']);
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder and create from template' }));
  expect(await screen.findByText('added to the workspace')).toBeTruthy();
  expect(call.mock.calls).toEqual([
    ['list_templates'],
    ['create_workspace', { path: 'fixture-folder', name: choice.name }],
    ['apply_template', { workspaceId: 'created', json: choice.json, scope: 'workspace' }],
  ]);
  fireEvent.click(screen.getByRole('button', { name: 'Open workspace' }));
  await waitFor(() => expect(onOpened).toHaveBeenCalledWith({ id: 'created' }));
});

test('joining can skip device setup entirely', async () => {
  const onOpened = vi.fn();
  call.mockResolvedValue({ id: 'joined' });
  render(<WorkspaceSetup mode="join" onOpened={onOpened} />);
  fireEvent.change(screen.getByLabelText('Join code'), { target: { value: 'fixture-code' } });
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder and join' }));
  expect(await screen.findByRole('button', { name: "Apply this workspace's setup to this device" })).toBeTruthy();
  expect(onOpened).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Open workspace' }));
  await waitFor(() => expect(onOpened).toHaveBeenCalledOnce());
  expect(call.mock.calls).toEqual([['join_workspace', { code: 'fixture-code', path: 'fixture-folder' }]]);
});
