import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { CrewRecipes } from './CrewRecipes';
import type { RecipePreview, RecipeV1 } from '../lib/recipes';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const recipe: RecipeV1 = {
  version: 1, id: 'bug-fixer', name: 'Bug fixer',
  template: { name: 'Bug fixer', description: 'Fix and review.', agents: [{ handle: 'fixer', cli: 'claude' }, { handle: 'rev', cli: 'hermes' }] },
  goal_template: '{goal}', required_tools: ['claude', 'hermes'], permissions: [], budget: { max_tokens: 400000, max_usd: null },
};
const preview = (missing: string[] = []): RecipePreview => ({
  recipe, sha256: 'f'.repeat(64), missing_tools: missing,
  tools: [{ id: 'claude', found: true }, { id: 'hermes', found: !missing.includes('hermes') }],
  permissions: ['Edit files in this workspace repository', 'No device is trusted'],
  budget: recipe.budget, budget_assumptions: ['Token cap 400000: checked before each dispatch'],
  gates: ['Activation creates a Draft plan only; nothing runs.'],
  blockers: missing.map((m) => `${m} CLI not found`),
});
const names = () => call.mock.calls.map((c) => c[0]);

function backend(p: RecipePreview) {
  call.mockImplementation(async (cmd) => {
    switch (cmd) {
      case 'recipe_list': return [recipe];
      case 'recipe_preview': return p;
      case 'recipe_request_approval': return { id: 'gate_1', action_sha256: p.sha256, expires_ms: 1, purpose: 'recipe' };
      case 'recipe_activate': return { id: 'plan_1', tasks: [{}, {}], state: 'draft' };
      default: throw new Error(String(cmd));
    }
  });
}

test('preview shows tools, permissions, budget and gates without running anything', async () => {
  backend(preview());
  render(<CrewRecipes workspaceId="ws" />);
  fireEvent.click(await screen.findByRole('button', { name: 'Preview Bug fixer' }));
  const box = await screen.findByLabelText('Recipe preview');
  expect(box.textContent).toContain('claude: found');
  expect(box.textContent).toContain('Edit files');
  expect(box.textContent).toContain('Token cap 400000');
  expect(box.textContent).toContain('Draft plan only');
  expect(names()).toEqual(['recipe_list', 'recipe_preview']);
});

test('missing tool blocks activation', async () => {
  backend(preview(['hermes']));
  render(<CrewRecipes workspaceId="ws" />);
  fireEvent.click(await screen.findByRole('button', { name: 'Preview Bug fixer' }));
  expect((await screen.findByRole('alert')).textContent).toContain('hermes CLI not found');
  expect(screen.getByText('missing')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Recipe goal'), { target: { value: 'fix it' } });
  expect((screen.getByRole('button', { name: 'Confirm I reviewed this recipe' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Create draft plan' }) as HTMLButtonElement).disabled).toBe(true);
  expect(names()).not.toContain('recipe_activate');
});

test('activation needs review confirmation and a goal, then creates only a draft', async () => {
  backend(preview());
  const onDraft = vi.fn();
  render(<CrewRecipes workspaceId="ws" onDraft={onDraft} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Preview Bug fixer' }));
  const create = await screen.findByRole('button', { name: 'Create draft plan' }) as HTMLButtonElement;
  expect(create.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('Recipe goal'), { target: { value: 'login crashes' } });
  expect(create.disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Confirm I reviewed this recipe' }));
  await waitFor(() => expect(create.disabled).toBe(false));
  fireEvent.click(create);
  await waitFor(() => expect(onDraft).toHaveBeenCalled());
  expect(call).toHaveBeenCalledWith('recipe_activate', { workspaceId: 'ws', recipe, approvedSha256: 'f'.repeat(64), goal: 'login crashes' });
  expect(names().some((n) => String(n).startsWith('plan_'))).toBe(false);
  expect(screen.getByRole('status').textContent).toContain('before anything runs');
});

test('a new preview invalidates the earlier review', async () => {
  backend(preview());
  render(<CrewRecipes workspaceId="ws" />);
  fireEvent.click(await screen.findByRole('button', { name: 'Preview Bug fixer' }));
  fireEvent.change(await screen.findByLabelText('Recipe goal'), { target: { value: 'x' } });
  fireEvent.click(screen.getByRole('button', { name: 'Confirm I reviewed this recipe' }));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Create draft plan' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Preview Bug fixer' }));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Create draft plan' }) as HTMLButtonElement).disabled).toBe(true));
});
