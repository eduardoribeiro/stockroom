import type { AssignedStock, BayUnit, StockItem, Material } from "../lib/types";
import { Swatch, input } from "./ui";

export const EXTERNAL_UNIT = 255;
export const TOOLHEAD_UNIT = 254;

const slotLabel = (unit: number, slot: number) =>
  unit === TOOLHEAD_UNIT ? "Toolhead" : unit === EXTERNAL_UNIT ? "External spool" : `${slot + 1}`;

/** Material the printer reports vs the class of the spool assigned in Stockroom. Colours are never compared:
 *  the printer's palette is fixed and rarely matches a real spool's colour. */
export function mismatch(reported: string | null, assigned: AssignedStock | undefined): string | null {
  if (!reported || !assigned) return null;
  return reported.toLowerCase() === assigned.material_class.toLowerCase() ? null : `Printer reports ${reported}, assigned spool is ${assigned.material_class}`;
}

interface Props {
  units: BayUnit[];
  active?: [number, number] | null;
  /** Assigned spool per "unit-slot". */
  assignments: Record<string, AssignedStock | undefined>;
  stock: StockItem[];
  materials: Material[];
  /** Spools currently assigned somewhere on this machine, by stock id -> "unit-slot". */
  assignedElsewhere: Record<string, string>;
  onAssign: (unit: number, slot: number, stockItemId: string | null) => void;
}

/** One column per CFS/AMS unit, rendered side-by-side, with spool assignment per slot. */
export function BayPanel({ units, active, assignments, stock, materials, assignedElsewhere, onAssign }: Props) {
  const mats = Object.fromEntries(materials.map((m) => [m.id, m]));
  const usable = stock.filter((s) => s.status !== "archived" && s.status !== "empty" && s.unit === "g");
  return (
    <div className="grid gap-4" style={{ gridTemplateColumns: `repeat(${Math.max(units.length, 1)}, minmax(0, 1fr))` }}>
      {units.map((u) => (
        <div key={u.unit_index} className="rounded-lg border border-zinc-800 p-3">
          <div className="mb-2 flex items-baseline justify-between text-xs font-semibold uppercase text-zinc-500">
            <span>{u.unit_index >= TOOLHEAD_UNIT ? u.name : `${u.name} ${u.unit_index + 1}`}</span>
            <span className="font-normal normal-case tabular-nums">
              {u.humidity_pct != null && `${u.humidity_pct.toFixed(0)}% RH`}{u.humidity_pct != null && u.temp_c != null && " · "}{u.temp_c != null && `${u.temp_c.toFixed(0)}°C`}
            </span>
          </div>
          <ul className="space-y-2">
            {u.slots.map((s) => {
              const key = `${u.unit_index}-${s.slot_index}`;
              const a = assignments[key];
              const isActive = s.state === "active" || (active?.[0] === u.unit_index && active?.[1] === s.slot_index);
              const pct = a ? Math.min(100, (a.remaining_qty / Math.max(a.initial_qty, 1)) * 100) : 0;
              const warn = mismatch(s.material_class, a);
              return (
                <li key={s.slot_index} className={`rounded-md border p-2 ${isActive ? "border-emerald-500 bg-emerald-500/10" : "border-zinc-800"}`}>
                  <div className="flex items-center gap-2 text-sm">
                    <span className="min-w-4 text-zinc-500">{slotLabel(u.unit_index, s.slot_index)}</span>
                    <Swatch hex={s.color_hex ?? a?.color_hex} />
                    <span className="truncate">{s.name ?? (a ? "—" : "Empty")}</span>
                    {s.material_class && <span className="ml-auto text-xs text-zinc-400">{s.material_class}</span>}
                  </div>
                  <select aria-label={`Spool in slot ${key}`} className={`${input} mt-1.5 w-full py-1 text-xs`} value={a?.stock_item_id ?? ""}
                    onChange={(e) => onAssign(u.unit_index, s.slot_index, e.target.value || null)}>
                    <option value="">No spool assigned</option>
                    {usable.map((x) => {
                      const m = mats[x.material_id];
                      const where = assignedElsewhere[x.id];
                      return (
                        <option key={x.id} value={x.id}>
                          {m ? `${m.brand} ${m.name}` : x.material_id} · {m?.material_class} · {x.remaining_qty.toFixed(0)} g{where && where !== key ? " (in another slot — will move)" : ""}
                        </option>
                      );
                    })}
                  </select>
                  {a && (
                    <div className="mt-1.5 flex items-center gap-2">
                      <div className="h-1.5 flex-1 overflow-hidden rounded bg-zinc-800">
                        <div className={`h-full ${pct < 15 ? "bg-amber-500" : "bg-zinc-400"}`} style={{ width: `${pct}%` }} />
                      </div>
                      <span className="w-14 text-right text-xs tabular-nums text-zinc-400">{a.remaining_qty.toFixed(0)} g</span>
                    </div>
                  )}
                  {warn && <p className="mt-1 text-xs text-amber-400">⚠ {warn}</p>}
                  {!a && s.state !== "empty" && !warn && <p className="mt-1 text-xs text-zinc-500">No spool assigned: filament used here won't be booked.</p>}
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}
