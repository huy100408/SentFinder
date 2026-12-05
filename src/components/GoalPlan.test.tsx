import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { GoalPlan } from './GoalPlan';
import type { PlanV1 } from '../lib/plans';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const task = (id: string, title: string) => ({ id, title, objective: title, assigned_agent: 'claude', assigned_device_id: 'd1', depends_on: [], test_commands: [], reviewer_agent: 'hermes', reviewer_device_id: 'd1' });
const plan = (over: Partial<PlanV1> = {}): PlanV1 => ({
  version: 1, id: 'plan_x', workspace_id: 'ws', goal: 'g', revision: 1, created_ms: 1,
  tasks: [task('task_a', 'Build'), task('task_b', 'Test')], budget: { max_tokens: null, max_usd: null }, state: 'draft', ...over,
});

function backend(initial: PlanV1, errors: string[] = []) {
  let current = initial;
  call.mockImplementation(async (cmd, args) => {
    const a = args as Record<string, unknown>;
    switch (cmd) {
      case 'plan_create': return current;
      case 'plan_validate': return errors;
      case 'plan_save': current = { ...(a.plan as PlanV1), revision: current.revision + 1, state: 'draft' }; return current;
      case 'plan_request_approval': current = { ...current, state: 'awaiting_approval' }; return { id: 'gate_1', action_sha256: 'h', expires_ms: 1, purpose: 'plan' };
      case 'plan_get': return current;
      case 'plan_hash': return 'abc123hash';
      case 'plan_approve': current = { ...current, state: 'approved' }; return current;
      case 'plan_start': current = { ...current, state: 'running' }; return current;
      default: throw new Error(String(cmd));
    }
  });
}
const names = () => call.mock.calls.map((c) => c[0]);

test('creates a draft from the goal text only when asked', async () => {
  backend(plan());
  render(<GoalPlan workspaceId="ws" />);
  expect(call).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText('Goal'), { target: { value: 'Build\nTest' } });
  fireEvent.click(screen.getByRole('button', { name: 'Create draft plan' }));
  expect(await screen.findByLabelText('Task 2 title')).toBeTruthy();
  expect(call).toHaveBeenCalledWith('plan_create', { workspaceId: 'ws', goal: 'Build\nTest' });
  expect(names()).not.toContain('plan_start');
});

test('shows validate_plan errors and blocks approval while invalid', async () => {
  backend(plan(), ['self review']);
  render(<GoalPlan workspaceId="ws" initialPlan={plan()} />);
  expect((await screen.findByRole('alert')).textContent).toContain('self review');
  expect((screen.getByRole('button', { name: 'Request approval' }) as HTMLButtonElement).disabled).toBe(true);
});

test('edits tasks, deps, agents, reviewer and budget then saves', async () => {
  backend(plan());
  render(<GoalPlan workspaceId="ws" initialPlan={plan()} />);
  fireEvent.change(screen.getByLabelText('Task 1 agent'), { target: { value: 'codex' } });
  fireEvent.change(screen.getByLabelText('Task 1 reviewer'), { target: { value: 'claude' } });
  fireEvent.click(screen.getByLabelText('Task 2 waits for Build'));
  fireEvent.change(screen.getByLabelText('Token budget'), { target: { value: '5000' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(names()).toContain('plan_save'));
  const sent = call.mock.calls.find((c) => c[0] === 'plan_save')![1] as { plan: PlanV1 };
  expect(sent.plan.tasks[0].assigned_agent).toBe('codex');
  expect(sent.plan.tasks[0].reviewer_agent).toBe('claude');
  expect(sent.plan.tasks[1].depends_on).toEqual(['task_a']);
  expect(sent.plan.budget.max_tokens).toBe(5000);
});

test('approval is explicit, shows the hash, and start needs approval', async () => {
  backend(plan());
  render(<GoalPlan workspaceId="ws" initialPlan={plan()} />);
  expect(screen.queryByRole('button', { name: 'Start crew' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Request approval' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Review approval hash' }));
  expect((await screen.findByLabelText('Approval hash')).textContent).toContain('abc123hash');
  expect(names()).not.toContain('plan_approve');
  fireEvent.click(screen.getByRole('button', { name: 'Approve on this desktop' }));
  expect(await screen.findByRole('button', { name: 'Start crew' })).toBeTruthy();
  expect(call).toHaveBeenCalledWith('plan_approve', { workspaceId: 'ws', planId: 'plan_x', planHash: 'abc123hash' });
  expect(names()).not.toContain('plan_start');
  fireEvent.click(screen.getByRole('button', { name: 'Start crew' }));
  await waitFor(() => expect(names()).toContain('plan_start'));
});

test('editing an approved plan hides start until saved and re-approved', async () => {
  backend(plan({ state: 'approved' }));
  render(<GoalPlan workspaceId="ws" initialPlan={plan({ state: 'approved' })} />);
  expect(screen.getByRole('button', { name: 'Start crew' })).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Task 1 title'), { target: { value: 'Changed' } });
  expect(screen.queryByRole('button', { name: 'Start crew' })).toBeNull();
  expect(screen.getByText(/earlier approval no longer applies/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(screen.getByText('Draft')).toBeTruthy());
  expect(screen.queryByRole('button', { name: 'Start crew' })).toBeNull();
});

test('backend refusal is displayed', async () => {
  call.mockImplementation(async (cmd) => { if (cmd === 'plan_validate') return []; throw new Error('Token budget reached'); });
  render(<GoalPlan workspaceId="ws" initialPlan={plan({ state: 'approved' })} />);
  fireEvent.click(screen.getByRole('button', { name: 'Start crew' }));
  expect((await screen.findByText('Token budget reached'))).toBeTruthy();
});
