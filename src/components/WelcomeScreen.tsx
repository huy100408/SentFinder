import { useState } from "react";
import * as api from "../lib/api";
import { isTauri } from "../lib/api";

export function WelcomeScreen({
  onOpened,
}: {
  onOpened: (id: string) => void;
}) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const tauri = isTauri();

  async function create() {
    setError(null);
    try {
      const path = await api.pickFolder();
      if (!path) return;
      const sum = await api.createWorkspace(path);
      onOpened(sum.id);
    } catch (e) {
      setError(String(e));
    }
  }

  async function join() {
    setError(null);
    try {
      const path = await api.pickFolder();
      if (!path) return;
      const sum = await api.joinWorkspace(code.trim(), path);
      onOpened(sum.id);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div className="flex h-full flex-col items-center justify-center gap-6 p-8">
      <h1 className="text-3xl font-semibold">SentFinder</h1>
      {!tauri && (
        <p className="rounded-2xl bg-[var(--bubble)] px-4 py-3 text-sm text-[var(--muted)]">
          Open in the SentFinder app to create or join a workspace.
        </p>
      )}
      <div className="flex flex-col gap-3">
        <button
          disabled={!tauri}
          onClick={create}
          className="rounded-2xl bg-[var(--accent)] px-6 py-3 font-medium text-white disabled:opacity-40"
        >
          Create Workspace
        </button>
        <div className="flex gap-2">
          <input
            value={code}
            onChange={(e) => setCode(e.target.value)}
            placeholder="sf1:… or SF-1234"
            className="rounded-2xl border border-[var(--border)] bg-[var(--bg-elev)] px-4 py-3"
          />
          <button
            disabled={!tauri || !code.trim()}
            onClick={join}
            className="rounded-2xl bg-[var(--bg-elev)] px-4 py-3 font-medium disabled:opacity-40"
          >
            Join Workspace
          </button>
        </div>
      </div>
      {error && <p className="text-sm text-rose-500">{error}</p>}
    </div>
  );
}
