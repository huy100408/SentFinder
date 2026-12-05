import { invoke } from '@tauri-apps/api/core';
import type { BudgetLimit, GateRequest, PlanV1 } from './plans';

export interface RecipeV1 {
  version: number; id: string; name: string;
  template: { name: string; description: string; agents: { handle: string; cli: string; command?: string | null }[]; [k: string]: unknown };
  goal_template: string; required_tools: string[]; permissions: string[]; budget: BudgetLimit;
}
export interface RecipePreview {
  recipe: RecipeV1;
  missing_tools: string[];
  tools: { id: string; found: boolean }[];
  permissions: string[];
  budget: BudgetLimit;
  budget_assumptions: string[];
  gates: string[];
  blockers: string[];
  sha256: string;
}

export const recipeList = () => invoke<RecipeV1[]>('recipe_list');
export const recipePreview = (workspaceId: string, recipe: RecipeV1) => invoke<RecipePreview>('recipe_preview', { workspaceId, recipe });
export const recipeRequestApproval = (workspaceId: string, recipe: RecipeV1) => invoke<GateRequest>('recipe_request_approval', { workspaceId, recipe });
export const recipeActivate = (workspaceId: string, recipe: RecipeV1, approvedSha256: string, goal: string) =>
  invoke<PlanV1>('recipe_activate', { workspaceId, recipe, approvedSha256, goal });
