import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { DeliveryInbox } from './DeliveryInbox';
import type { DeliveryCard } from '../lib/deliveries';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const gate = { actor_agent: 'a', actor_device_id: 'd', subject_sha256: 'a'.repeat(64), passed: true, evidence: [] };
function card(over: Partial<DeliveryCard> = {}): DeliveryCard {
  return {
    delivery: { version: 1, id: 'dlv_1', plan_id: 'p', task_id: 't', created_ms: 1, summary: 'Add widget', commit: 'abcdef1234567', test: gate, review: gate, evidence: [] },
    diff_stat: ' a.rs | 2 +-\n 1 file changed',
    test: { status: 'passed', command: 'cargo test', exit_code: 0, output: 'ok 3 tests', output_truncated: false, missing: [] },
    review: { verdict: 'approved', reviewer_agent: 'rev', note: 'fine' },
    commit: 'abcdef1234567', local_status: 'pending', followup_task_id: null, blockers: [], locally_verified: true, ...over,
  };
}

test('shows changed files, test evidence, verdict and commit', async () => {
  call.mockResolvedValue([card()]);
  render(<DeliveryInbox workspaceId="ws" />);
  expect(await screen.findByText('Add widget')).toBeTruthy();
  expect(screen.getByText(/1 file changed/)).toBeTruthy();
  expect(screen.getByText('cargo test')).toBeTruthy();
  expect(screen.getByText(/exit 0/)).toBeTruthy();
  expect(screen.getByText('ok 3 tests')).toBeTruthy();
  expect(screen.getByText('Approved')).toBeTruthy();
  expect(screen.getByText('abcdef123456')).toBeTruthy();
});

test('missing evidence is labelled missing, not success, and approve is disabled', async () => {
  call.mockResolvedValue([card({
    diff_stat: null, commit: null,
    test: { status: 'missing', command: null, exit_code: null, output: null, output_truncated: false, missing: ['test result'] },
    review: { verdict: 'missing', reviewer_agent: 'rev', note: null },
    blockers: ['Test evidence is missing.'],
  })]);
  render(<DeliveryInbox workspaceId="ws" />);
  expect(await screen.findByText('Test evidence missing')).toBeTruthy();
  expect(screen.getByText('Review verdict missing')).toBeTruthy();
  expect(screen.getByText('Diff stat missing')).toBeTruthy();
  expect(screen.getByText('Commit missing')).toBeTruthy();
  expect(screen.queryByText('Passed')).toBeNull();
  expect((screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement).disabled).toBe(true);
});

test('approve calls the backend once and shows accepted', async () => {
  call.mockImplementation(async (cmd) => cmd === 'delivery_inbox' ? [card()] : card({ local_status: 'accepted' }));
  render(<DeliveryInbox workspaceId="ws" />);
  const btn = await screen.findByRole('button', { name: 'Approve' });
  fireEvent.click(btn); fireEvent.click(btn);
  expect(await screen.findByText('Accepted')).toBeTruthy();
  expect(call.mock.calls.filter(c => c[0] === 'delivery_approve')).toEqual([['delivery_approve', { workspaceId: 'ws', deliveryId: 'dlv_1' }]]);
});

test('request changes needs a note and creates the follow-up task', async () => {
  call.mockImplementation(async (cmd) => cmd === 'delivery_inbox' ? [card()] : card({ local_status: 'changes_requested', followup_task_id: 'task-9' }));
  render(<DeliveryInbox workspaceId="ws" />);
  fireEvent.click(await screen.findByRole('button', { name: 'Request changes' }));
  const submit = screen.getByRole('button', { name: 'Create follow-up task' }) as HTMLButtonElement;
  expect(submit.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('What should change?'), { target: { value: 'rename it' } });
  fireEvent.click(submit);
  await waitFor(() => expect(call).toHaveBeenCalledWith('delivery_request_changes', { workspaceId: 'ws', deliveryId: 'dlv_1', note: 'rename it' }));
  expect(await screen.findByText(/Follow-up task created \(task-9\)/)).toBeTruthy();
});

test('backend refusal is displayed', async () => {
  call.mockImplementation(async (cmd) => { if (cmd === 'delivery_inbox') return [card()]; throw new Error('cannot approve'); });
  render(<DeliveryInbox workspaceId="ws" />);
  fireEvent.click(await screen.findByRole('button', { name: 'Approve' }));
  expect((await screen.findByRole('alert')).textContent).toContain('cannot approve');
});

test('peer-forged delivery shows Unverified and Approve is disabled', async () => {
  call.mockResolvedValue([card({ locally_verified: false, blockers: ['Unverified (from peer): no matching local run on this device produced this delivery.'] })]);
  render(<DeliveryInbox workspaceId="ws" />);
  expect(await screen.findByText('Unverified (from peer)')).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement).disabled).toBe(true);
});
