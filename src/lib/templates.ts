import { invoke } from '@tauri-apps/api/core';

export interface TemplateChoice { name: string; description: string; counts: string; json: string }
export interface TemplateReport {
  template: string;
  scope: 'workspace' | 'device';
  items: { kind: string; name: string; status: 'applied' | 'skipped' | 'hint'; detail: string }[];
  warnings: string[];
}

export const listTemplates = () => invoke<TemplateChoice[]>('list_templates');
export const applyTemplate = (workspaceId: string, json: string, scope: TemplateReport['scope']) => invoke<TemplateReport>('apply_template', { workspaceId, json, scope });
export const applyWorkspaceDeviceTemplate = (workspaceId: string) => invoke<TemplateReport>('apply_workspace_device_template', { workspaceId });
export const saveWorkspaceTemplate = (workspaceId: string) => invoke<boolean>('save_workspace_template', { workspaceId });

export async function readTemplateFile(file: File): Promise<TemplateChoice> {
  if (!file.name.toLowerCase().endsWith('.sftemplate.json')) throw new Error('Choose a .sftemplate.json file.');
  if (file.size > 256 * 1024) throw new Error('Templates must be 256 KB or smaller.');
  return invoke<TemplateChoice>('inspect_template', { json: await file.text() });
}
