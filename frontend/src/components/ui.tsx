import type { ReactNode } from "react";
import type { CheckStatus, MachineState } from "../lib/types";

export const Card = ({ title, children, right }: { title?: string; children: ReactNode; right?: ReactNode }) => (
  <section className="rounded-xl border border-zinc-800 bg-zinc-900/60 p-4">
    {(title || right) && (
      <header className="mb-3 flex items-center justify-between">
        <h2 className="text-sm font-semibold uppercase tracking-wide text-zinc-400">{title}</h2>
        {right}
      </header>
    )}
    {children}
  </section>
);

const stateColors: Record<string, string> = {
  idle: "bg-zinc-700 text-zinc-200", heating: "bg-amber-600/30 text-amber-300", printing: "bg-emerald-600/30 text-emerald-300",
  paused: "bg-sky-600/30 text-sky-300", error: "bg-red-600/30 text-red-300", offline: "bg-zinc-800 text-zinc-500",
  ok: "bg-emerald-600/30 text-emerald-300", low: "bg-amber-600/30 text-amber-300", mismatch: "bg-red-600/30 text-red-300", missing: "bg-red-600/30 text-red-300",
};
export const Badge = ({ kind, children }: { kind: MachineState | CheckStatus | string; children?: ReactNode }) => (
  <span className={`rounded-full px-2 py-0.5 text-xs font-medium ${stateColors[kind] ?? "bg-zinc-700 text-zinc-200"}`}>{children ?? kind}</span>
);

export const ProgressBar = ({ value }: { value: number }) => (
  <div className="h-2 w-full overflow-hidden rounded bg-zinc-800">
    <div className="h-full bg-emerald-500 transition-all" style={{ width: `${Math.round(value * 100)}%` }} />
  </div>
);

export const Swatch = ({ hex }: { hex?: string | null }) => (
  <span className="inline-block h-4 w-4 rounded-full border border-zinc-600" style={{ background: hex ?? "transparent" }} />
);

export const Empty = ({ children }: { children: ReactNode }) => <p className="py-6 text-center text-sm text-zinc-500">{children}</p>;

export const btn = "rounded-md bg-zinc-800 px-3 py-1.5 text-sm hover:bg-zinc-700 disabled:opacity-50";
export const btnPrimary = "rounded-md bg-emerald-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-emerald-500 disabled:opacity-50";
export const input = "rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1.5 text-sm outline-none focus:border-emerald-500";

export const fmtTemp = (t?: { current: number; target: number } | null) => (t ? `${t.current.toFixed(0)}° / ${t.target.toFixed(0)}°` : "—");
export const fmtEta = (s?: number | null) => (s == null ? "—" : `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`);
