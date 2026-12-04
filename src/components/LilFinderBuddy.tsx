import { LilFinderMascot } from "./LilFinderMascot";

export function LilFinderBuddy({ onClick, active, thinking }: { onClick: () => void; active: boolean; thinking: boolean }) {
  return <button type="button" className="sf-btn sf-icon sf-buddy" onClick={onClick} aria-label="Open Lil Finder assistant" aria-pressed={active} title="Open Lil Finder assistant">
    <LilFinderMascot className="h-7 w-7" thinking={thinking} />
  </button>;
}
