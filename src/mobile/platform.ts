/** Phone detection. The iPhone build loads the same web UI as the desktop app; this picks the phone layout. */

export const MOBILE_MAX_WIDTH = 640;

interface Env {
  userAgent: string;
  platform: string;
  maxTouchPoints: number;
  search: string;
  width: number;
}

function readEnv(): Env | null {
  if (typeof window === "undefined" || typeof navigator === "undefined") return null;
  return {
    userAgent: navigator.userAgent ?? "",
    platform: navigator.platform ?? "",
    maxTouchPoints: navigator.maxTouchPoints ?? 0,
    search: window.location?.search ?? "",
    width: window.innerWidth ?? 0,
  };
}

/** iPhone / iPod / iPad (iPadOS reports itself as a touch-capable "MacIntel"). */
export function isIosEnv(env: Pick<Env, "userAgent" | "platform" | "maxTouchPoints">): boolean {
  if (/iPhone|iPad|iPod/i.test(env.userAgent)) return true;
  return env.platform === "MacIntel" && env.maxTouchPoints > 1;
}

/** `?ui=mobile` / `?ui=desktop` force a layout (handy in a browser); otherwise iOS or a narrow viewport = phone. */
export function chooseMobileUi(env: Env): boolean {
  const forced = new URLSearchParams(env.search).get("ui");
  if (forced === "mobile") return true;
  if (forced === "desktop") return false;
  return isIosEnv(env) || (env.width > 0 && env.width <= MOBILE_MAX_WIDTH);
}

export function isMobileUi(): boolean {
  const env = readEnv();
  return env ? chooseMobileUi(env) : false;
}
