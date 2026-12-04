import { useState } from "react";

type Props = {
  className?: string;
  waving?: boolean;
  bouncing?: boolean;
};

export function LilFinderMascot({ className = "h-16 w-16", waving = true, bouncing }: Props) {
  const [broken, setBroken] = useState(false);
  const motion = [waving ? "anim-float" : "", bouncing ? "anim-bounce" : ""].join(" ");

  if (broken) {
    return (
      <svg
        data-testid="lil-finder-fallback"
        viewBox="0 0 64 64"
        className={`${className} ${motion}`}
        aria-label="Lil Finder"
      >
        <ellipse cx="32" cy="40" rx="18" ry="16" fill="#A8E1FF" />
        <path d="M14 40 Q14 24 32 22 Q50 24 50 40 Q50 54 32 56 Q14 54 14 40Z" fill="#0A84FF" />
        <clipPath id="lf-face">
          <circle cx="32" cy="28" r="16" />
        </clipPath>
        <circle cx="32" cy="28" r="16" fill="#A8E1FF" />
        <rect x="32" y="12" width="16" height="32" fill="#0A84FF" clipPath="url(#lf-face)" />
        <circle cx="26" cy="26" r="2.2" fill="#111" />
        <circle cx="38" cy="26" r="2.2" fill="#111" />
        <path d="M26 34 Q32 38 38 34" stroke="#111" strokeWidth="1.6" fill="none" strokeLinecap="round" />
        <g className={waving ? "anim-wave" : ""}>
          <path d="M48 36 Q58 28 56 18" stroke="#0A84FF" strokeWidth="5" fill="none" strokeLinecap="round" />
        </g>
      </svg>
    );
  }

  return (
    <img
      src="/lil-finder.png"
      alt="Lil Finder"
      className={`${className} ${motion} object-contain`}
      onError={() => setBroken(true)}
    />
  );
}
