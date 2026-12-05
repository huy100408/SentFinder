import { invoke } from '@tauri-apps/api/core';

export interface VoiceSummarySettings {
  run_enabled: boolean;
  run_agents: string[];
  daily_enabled: boolean;
  daily_time: string;
}
export interface Playback {
  kind: 'run' | 'daily';
  text: string;
  audio: string | null;
  audio_error: string | null;
}

export const NO_FISH_KEY = 'Add a Fish Audio key in Settings';
export const getVoiceSummarySettings = (workspaceId: string) => invoke<VoiceSummarySettings>('get_voice_summary_settings', { workspaceId });
export const setVoiceSummarySettings = (workspaceId: string, settings: VoiceSummarySettings) => invoke<VoiceSummarySettings>('set_voice_summary_settings', { workspaceId, settings });
export const pollVoiceSummary = (workspaceId: string, preview = false) => invoke<Playback | null>('poll_voice_summary', { workspaceId, preview });

export function audioUrl(encoded: string): string {
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }));
}
