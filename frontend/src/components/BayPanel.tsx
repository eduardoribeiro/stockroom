import type { BayUnit } from "../lib/types";
import { Swatch } from "./ui";

/** One column per CFS/AMS unit, rendered side-by-side. */
export function BayPanel({ units, active }: { units: BayUnit[]; active?: [number, number] | null }) {
  return (
    <div className="grid gap-4" style={{ gridTemplateColumns: `repeat(${Math.max(units.length, 1)}, minmax(0, 1fr))` }}>
      {units.map((u) => (
        <div key={u.unit_index} className="rounded-lg border border-zinc-800 p-3">
          <div className="mb-2 text-xs font-semibold uppercase text-zinc-500">{u.name} {u.unit_index + 1}</div>
          <ul className="space-y-2">
            {u.slots.map((s) => {
              const isActive = s.state === "active" || (active?.[0] === u.unit_index && active?.[1] === s.slot_index);
              const pct = s.remaining_g == null ? 0 : Math.min(100, (s.remaining_g / 1000) * 100);
              return (
                <li key={s.slot_index} className={`rounded-md border p-2 ${isActive ? "border-emerald-500 bg-emerald-500/10" : "border-zinc-800"}`}>
                  <div className="flex items-center gap-2 text-sm">
                    <span className="w-4 text-zinc-500">{s.slot_index + 1}</span>
                    <Swatch hex={s.color_hex} />
                    <span className="truncate">{s.name ?? "Empty"}</span>
                    {s.material_class && <span className="ml-auto text-xs text-zinc-400">{s.material_class}</span>}
                  </div>
                  <div className="mt-1.5 flex items-center gap-2">
                    <div className="h-1.5 flex-1 overflow-hidden rounded bg-zinc-800">
                      <div className={`h-full ${pct < 15 ? "bg-amber-500" : "bg-zinc-400"}`} style={{ width: `${pct}%` }} />
                    </div>
                    <span className="w-14 text-right text-xs tabular-nums text-zinc-400">{s.remaining_g == null ? "—" : `${s.remaining_g.toFixed(0)} g`}</span>
                  </div>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}
