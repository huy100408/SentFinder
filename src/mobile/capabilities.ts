import * as api from "../lib/api";

/**
 * Some native commands ship in newer builds only (steer, statistics). The phone UI shows those features
 * only when the running app has them: calling a command that is not registered rejects with
 * "Command <name> not found", while a registered one rejects about the missing arguments instead.
 */
export function isMissingCommand(error: unknown, command: string): boolean {
  const text = String(error instanceof Error ? error.message : error);
  return new RegExp(`command\\s+${command}\\s+not\\s+found`, "i").test(text);
}

const probes = new Map<string, Promise<boolean>>();

export function hasCommand(command: string): Promise<boolean> {
  if (!api.isTauri()) return Promise.resolve(false);
  let p = probes.get(command);
  if (!p) {
    p = import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke(command, {}))
      .then(() => true, (e) => !isMissingCommand(e, command));
    probes.set(command, p);
  }
  return p;
}

export async function invokeCommand<T>(command: string, args: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

export function resetCapabilityCache(): void {
  probes.clear();
}
