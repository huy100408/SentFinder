import { LilFinderMascot } from "./LilFinderMascot";

export function LilFinderBuddy({ onClick, bounce }: { onClick: () => void; bounce?: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="fixed bottom-6 right-6 z-40 rounded-full bg-[var(--bg-elev)] p-2 shadow-xl"
      aria-label="Lil Finder"
    >
      <LilFinderMascot className="h-16 w-16" bouncing={bounce} />
    </button>
  );
}
