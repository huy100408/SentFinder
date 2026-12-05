import type { AgentStatus, Platform } from "../lib/types";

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
  if (platform === "linux") {
    return (
      <svg viewBox="0 0 24 24" className="h-4 w-4" aria-label="Linux" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <rect x="3" y="4" width="18" height="14" rx="2.5" />
        <path d="m7.5 9 3 2.5-3 2.5M12.5 14h4M8 21h8" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 24 24" className="h-4 w-4" aria-label="Device">
      <circle cx="12" cy="12" r="8" fill="currentColor" />
    </svg>
  );
}

export function AgentAvatar({ handle, status, size = 28, inline = false }: { handle: string; status?: AgentStatus; size?: number; inline?: boolean }) {
  const h = handle.replace(/^@/, "").toLowerCase();
  const family = h.split(/[-_]/)[0];
  const icon =
    family === "hermes" || family === "codex" || family === "claude"
      ? <img src={`/agents/${family}.png`} alt="" width={size} height={size} style={{ borderRadius: "24%", objectFit: "contain" }} />
      : (
      <span className="sf-avatar-initial" style={{ width: size, height: size, fontSize: Math.round(size * 0.44) }}>{h.slice(0, 1).toUpperCase()}</span>
    );
  const Wrapper = inline ? "span" : "div";
  return (
    <Wrapper className="sf-avatar" data-status={status} style={{ width: size, height: size }} title={`${h}${status ? ` · ${status.replaceAll("_", " ")}` : ""}`}>
      {icon}
      {status === "idle" && <span className="sf-dot sf-dot-ok" aria-label="Online" />}
      {status === "working" && <span className="sf-dot sf-dot-sky sf-dot-pulse" aria-label="Working" />}
      {status === "awaiting_approval" && <span className="sf-dot sf-dot-warn sf-dot-pulse" aria-label="Awaiting approval" />}
    </Wrapper>
  );
}
