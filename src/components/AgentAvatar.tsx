import type { AgentStatus, Platform } from "../lib/types";

function HermesSvg() {
  return (
    <svg viewBox="0 0 32 32" className="h-7 w-7">
      <circle cx="16" cy="16" r="15" fill="#6d28d9" />
      <path d="M8 20c2-8 14-8 16 0" fill="#fbbf24" />
      <circle cx="12" cy="13" r="2" fill="#fff" />
      <circle cx="20" cy="13" r="2" fill="#fff" />
    </svg>
  );
}
function CodexSvg() {
  return (
    <svg viewBox="0 0 32 32" className="h-7 w-7">
      <rect x="2" y="2" width="28" height="28" rx="8" fill="#111827" />
      <text x="16" y="21" textAnchor="middle" fontSize="12" fill="#34d399" fontFamily="monospace">
        {">_"}
      </text>
    </svg>
  );
}
function ClaudeSvg() {
  return (
    <svg viewBox="0 0 32 32" className="h-7 w-7">
      <circle cx="16" cy="16" r="15" fill="#d97706" />
      <path d="M10 20 L16 8 L22 20 Z" fill="#fff" />
    </svg>
  );
}

export function DeviceIcon({ platform }: { platform: Platform }) {
  if (platform === "macos") {
    return (
      <svg viewBox="0 0 24 24" className="h-4 w-4" aria-label="macOS">
        <path
          fill="currentColor"
          d="M16.4 12.3c0-2.3 1.9-3.4 2-3.5-1.1-1.6-2.8-1.8-3.4-1.8-1.4-.2-2.8.9-3.5.9s-1.8-1-3-1c-1.5 0-3 .9-3.8 2.3-1.6 2.8-.4 7 1.2 9.3.8 1.1 1.7 2.3 2.9 2.3 1.2 0 1.6-.7 3-.7s1.8.7 3 .7 2-.9 2.8-2c.9-1.2 1.2-2.4 1.2-2.5-.1 0-2.3-.9-2.4-3.5z"
        />
      </svg>
    );
  }
  if (platform === "windows") {
    return (
      <svg viewBox="0 0 24 24" className="h-4 w-4" aria-label="Windows">
        <path fill="currentColor" d="M3 5.5 11 4.4v7.1H3zm8.5-.1 9.5-1.4v8.6h-9.5zM3 13.1h8v7.4L3 19.4zm8.5.1h9.5V22l-9.5-1.3z" />
      </svg>
    );
  }
  if (platform === "ios") {
    return (
      <svg viewBox="0 0 24 24" className="h-4 w-4" aria-label="iOS">
        <rect x="7" y="2" width="10" height="20" rx="2" fill="currentColor" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 24 24" className="h-4 w-4">
      <circle cx="12" cy="12" r="8" fill="currentColor" />
    </svg>
  );
}

export function AgentAvatar({
  handle,
  status,
}: {
  handle: string;
  status?: AgentStatus;
}) {
  const h = handle.replace(/^@/, "").toLowerCase();
  const family = h.split("-")[0];
  const icon = family === "hermes" ? <HermesSvg /> : family === "codex" ? <CodexSvg /> : family === "claude" ? <ClaudeSvg /> : (
    <div className="flex h-7 w-7 items-center justify-center rounded-full bg-[var(--accent)] text-xs text-white">
      {h.slice(0, 1).toUpperCase()}
    </div>
  );
  return (
    <div className="relative inline-flex" title={`${h}${status ? ` · ${status}` : ""}`}>
      <div>{icon}</div>
      {status === "idle" && <span className="sf-avatar-presence sf-presence" aria-label="Online" />}
      {status === "working" && (
        <span className="absolute -bottom-0.5 -right-0.5 flex gap-0.5">
          <i className="h-1 w-1 rounded-full bg-[var(--accent)]" style={{ animation: "dots 1s infinite" }} />
          <i className="h-1 w-1 rounded-full bg-[var(--accent)]" style={{ animation: "dots 1s 0.2s infinite" }} />
          <i className="h-1 w-1 rounded-full bg-[var(--accent)]" style={{ animation: "dots 1s 0.4s infinite" }} />
        </span>
      )}
      {status === "awaiting_approval" && (
        <span className="anim-pulse-amber absolute -right-0.5 -top-0.5 h-2.5 w-2.5 rounded-full bg-amber-400" />
      )}
    </div>
  );
}
