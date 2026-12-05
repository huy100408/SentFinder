import { useEffect, useId, useRef, useState } from "react";
import { formatDay } from "../lib/stats";

/** Inline-SVG charts (no chart library). Colours come from theme CSS variables via stats.css classes. */

export interface Point { label: string; value: number | null; value2?: number; note?: string }

const H = 168;
const PAD = { l: 40, r: 8, t: 10, b: 24 };

/** 1, 2, 2.5, 5, 10 × 10ⁿ at or above `v`. */
export function niceMax(v: number): number {
  if (!(v > 0)) return 1;
  const pow = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * pow >= v) return m * pow;
  return 10 * pow;
}

/** Width of the element, tracked with a ResizeObserver (falls back to `fallback` where unavailable). */
function useWidth(fallback = 640) {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(fallback);
  useEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const read = () => { const width = Math.floor(el.getBoundingClientRect().width); if (width > 80) setW(width); };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, w] as const;
}

function xLabels(count: number, width: number): Set<number> {
  const fit = Math.max(2, Math.floor((width - PAD.l - PAD.r) / 56));
  const step = Math.max(1, Math.ceil(count / fit));
  const out = new Set<number>();
  for (let i = count - 1; i >= 0; i -= step) out.add(i);
  return out;
}

function Axes({ w, max, fmt, labels, data, plotW }: { w: number; max: number; fmt: (n: number) => string; labels: Set<number>; data: Point[]; plotW: number }) {
  const plotH = H - PAD.t - PAD.b;
  const step = plotW / Math.max(1, data.length);
  return (
    <g aria-hidden>
      {[0, 0.5, 1].map((f) => {
        const y = PAD.t + plotH * (1 - f);
        return <g key={f}><line className="st-grid" x1={PAD.l} x2={w - PAD.r} y1={y} y2={y} /><text className="st-axis" x={PAD.l - 6} y={y + 3} textAnchor="end">{fmt(max * f)}</text></g>;
      })}
      {data.map((d, i) => labels.has(i) && <text key={d.label + i} className="st-axis" x={PAD.l + step * i + step / 2} y={H - 7} textAnchor="middle">{formatDay(d.label)}</text>)}
    </g>
  );
}

function summary(data: Point[], fmt: (n: number) => string, total: number, unit: string): string {
  const points = data.flatMap((d) => d.value == null ? [] : [{ label: d.label, value: d.value + (d.value2 ?? 0) }]);
  if (!points.length) return "no data";
  const peak = points.reduce((a, b) => b.value > a.value ? b : a);
  const span = points.length === data.length ? `${data.length} days` : `data for ${points.length} of ${data.length} days`;
  return `${span}, total ${fmt(total)}${unit ? ` ${unit}` : ""}, peak ${fmt(peak.value)} on ${formatDay(peak.label)}`;
}

/** Daily bars; with `value2` the second series is stacked on top (e.g. failed runs, output tokens). */
export function BarChart({ data, label, fmt = (n) => String(Math.round(n)), unit = "", name1 = "", name2 = "", tone = "accent", tone2 = "danger" }: {
  data: Point[]; label: string; fmt?: (n: number) => string; unit?: string; name1?: string; name2?: string; tone?: "accent" | "success" | "warn"; tone2?: "danger" | "warn" | "soft";
}) {
  const [ref, w] = useWidth();
  const id = useId();
  const total = data.reduce((s, d) => s + (d.value ?? 0) + (d.value2 ?? 0), 0);
  const max = niceMax(Math.max(0, ...data.map((d) => (d.value ?? 0) + (d.value2 ?? 0))));
  const plotW = w - PAD.l - PAD.r, plotH = H - PAD.t - PAD.b;
  const step = plotW / Math.max(1, data.length);
  const bw = Math.max(2, Math.min(34, step * 0.7));
  const labels = xLabels(data.length, w);
  return (
    <div ref={ref} className="st-chart">
      <svg width={w} height={H} viewBox={`0 0 ${w} ${H}`} role="img" aria-labelledby={id} data-testid="st-bar-chart">
        <title id={id}>{`${label}: ${summary(data, fmt, total, unit)}`}</title>
        <Axes w={w} max={max} fmt={fmt} labels={labels} data={data} plotW={plotW} />
        {data.map((d, i) => {
          const x = PAD.l + step * i + (step - bw) / 2;
          const h1 = ((d.value ?? 0) / max) * plotH, h2 = ((d.value2 ?? 0) / max) * plotH;
          const tip = `${formatDay(d.label)}: ${d.value == null ? "unavailable" : `${fmt(d.value)}${name1 ? ` ${name1}` : unit ? ` ${unit}` : ""}${d.value2 ? `, ${fmt(d.value2)} ${name2}` : ""}`}`;
          return (
            <g key={d.label} className="st-bar-group" data-testid="st-bar">
              <title>{tip}</title>
              <rect className="st-hit" x={PAD.l + step * i} y={PAD.t} width={step} height={plotH} />
              {h1 > 0 && <rect className={`st-bar st-tone-${tone}`} x={x} y={PAD.t + plotH - h1 - h2} width={bw} height={h1} rx={Math.min(3, bw / 2)} />}
              {!!d.value2 && d.value2 > 0 && <rect className={`st-bar st-tone-${tone2}`} x={x} y={PAD.t + plotH - h2} width={bw} height={h2} rx={Math.min(3, bw / 2)} />}
            </g>
          );
        })}
      </svg>
      {(name1 || name2) && <p className="st-legend" aria-hidden><i className={`st-swatch st-tone-${tone}`} /> {name1}{name2 && <><i className={`st-swatch st-tone-${tone2}`} /> {name2}</>}</p>}
    </div>
  );
}

/** Daily line. Missing values break the line rather than drawing a drop to zero. */
export function LineChart({ data, label, fmt = (n) => String(Math.round(n)), unit = "" }: {
  data: Point[]; label: string; fmt?: (n: number) => string; unit?: string;
}) {
  const [ref, w] = useWidth();
  const id = useId();
  const total = data.reduce((s, d) => s + (d.value ?? 0), 0);
  const max = niceMax(Math.max(0, ...data.map((d) => d.value ?? 0)));
  const plotW = w - PAD.l - PAD.r, plotH = H - PAD.t - PAD.b;
  const step = plotW / Math.max(1, data.length);
  const pts = data.map((d, i) => d.value == null ? null : [PAD.l + step * i + step / 2, PAD.t + plotH - (d.value / max) * plotH] as const);
  const line = pts.map((point, i) => point ? `${pts[i - 1] ? "L" : "M"}${point[0].toFixed(1)} ${point[1].toFixed(1)}` : "").join(" ");
  const labels = xLabels(data.length, w);
  return (
    <div ref={ref} className="st-chart">
      <svg width={w} height={H} viewBox={`0 0 ${w} ${H}`} role="img" aria-labelledby={id} data-testid="st-line-chart">
        <title id={id}>{`${label}: ${summary(data, fmt, total, unit)}`}</title>
        <Axes w={w} max={max} fmt={fmt} labels={labels} data={data} plotW={plotW} />
        {line && <path className="st-line" d={line} fill="none" />}
        {data.map((d, i) => (
          <g key={d.label} data-testid="st-point">
            <title>{`${formatDay(d.label)}: ${d.value == null ? "unavailable" : `${fmt(d.value)}${unit ? ` ${unit}` : ""}${d.note ? ` · ${d.note}` : ""}`}`}</title>
            <rect className="st-hit" x={PAD.l + step * i} y={PAD.t} width={step} height={plotH} />
            {pts[i] && (data.length <= 31 || (!pts[i - 1] && !pts[i + 1])) && <circle className="st-dot" cx={pts[i][0]} cy={pts[i][1]} r={3} />}
          </g>
        ))}
      </svg>

    </div>
  );
}

/** Horizontal bars for a ranked list (top senders, models). */
export function RankBars({ rows, label, fmt = (n) => String(n) }: { rows: { name: string; value: number; hint?: string }[]; label: string; fmt?: (n: number) => string }) {
  const max = Math.max(1, ...rows.map((r) => r.value));
  return (
    <ul className="st-rank" aria-label={label}>
      {rows.map((r) => (
        <li key={r.name}>
          <span className="st-rank-name" title={r.name}>{r.name}</span>
          <span className="st-rank-track" aria-hidden><i style={{ width: `${Math.max(3, (r.value / max) * 100)}%` }} /></span>
          <span className="st-rank-val">{fmt(r.value)}{r.hint ? <small> {r.hint}</small> : null}</span>
        </li>
      ))}
    </ul>
  );
}

/** A progress bar that turns amber near the limit and red past it. */
export function BudgetBar({ spent, limit, label, text }: { spent: number; limit: number; label: string; text: string }) {
  const ratio = limit > 0 ? spent / limit : 0;
  const tone = ratio >= 1 ? "over" : ratio >= 0.8 ? "near" : "ok";
  return (
    <div className="st-budget" data-tone={tone}>
      <div className="st-budget-track" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.min(100, Math.round(ratio * 100))} aria-valuetext={text}>
        <i style={{ width: `${Math.min(100, ratio * 100)}%` }} />
      </div>
      <span className="st-budget-text">{text}</span>
    </div>
  );
}
