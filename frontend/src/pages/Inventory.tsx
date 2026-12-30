import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, del, patch, post } from "../lib/api";
import type { Material, StockItem } from "../lib/types";
import { Card, Empty, Swatch, btn, btnPrimary, input } from "../components/ui";

export default function Inventory() {
  const qc = useQueryClient();
  const { data: materials = [] } = useQuery({ queryKey: ["materials"], queryFn: () => api<Material[]>("/materials") });
  const { data: stock = [] } = useQuery({ queryKey: ["stock"], queryFn: () => api<StockItem[]>("/stock-items") });
  const refresh = () => { qc.invalidateQueries({ queryKey: ["materials"] }); qc.invalidateQueries({ queryKey: ["stock"] }); };

  const [m, setM] = useState({ brand: "", name: "", material_class: "PLA" });
  const addMaterial = useMutation({ mutationFn: () => post("/materials", m), onSuccess: () => { setM({ ...m, name: "" }); refresh(); } });
  const [s, setS] = useState({ material_id: "", color_hex: "#888888", initial_qty: 1000, location: "" });
  const addStock = useMutation({
    mutationFn: () => post("/stock-items", { material_id: s.material_id, variant: { color_hex: s.color_hex }, initial_qty: s.initial_qty, location: s.location || null }),
    onSuccess: refresh,
  });
  const setRemaining = useMutation({ mutationFn: ({ id, v }: { id: string; v: number }) => patch(`/stock-items/${id}`, { remaining_qty: v }), onSuccess: refresh });
  const remove = useMutation({ mutationFn: (p: string) => del(p), onSuccess: refresh });
  const byId = Object.fromEntries(materials.map((x) => [x.id, x]));

  return (
    <div className="space-y-6">
      <Card title="Stock">
        {stock.length === 0 ? <Empty>No stock yet.</Empty> : (
          <table className="w-full text-left text-sm">
            <thead className="text-xs text-zinc-500"><tr><th className="py-1">Material</th><th>Class</th><th>Location</th><th>Remaining</th><th /></tr></thead>
            <tbody>
              {stock.map((x) => {
                const mat = byId[x.material_id];
                return (
                  <tr key={x.id} className="border-t border-zinc-800">
                    <td className="py-2"><Swatch hex={x.variant.color_hex} /> <span className="ml-1">{mat ? `${mat.brand} ${mat.name}` : x.material_id}</span></td>
                    <td className="text-zinc-400">{mat?.material_class}</td>
                    <td className="text-zinc-400">{x.location ?? "—"}</td>
                    <td>
                      <input className={`${input} w-24 tabular-nums`} type="number" defaultValue={x.remaining_qty} key={x.remaining_qty}
                        onBlur={(e) => { const v = Number(e.target.value); if (v !== x.remaining_qty) setRemaining.mutate({ id: x.id, v }); }} /> {x.unit}
                      <span className="ml-2 text-xs text-zinc-500">of {x.initial_qty}</span>
                    </td>
                    <td className="text-right"><button className={btn} onClick={() => remove.mutate(`/stock-items/${x.id}`)}>Delete</button></td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
        <form className="mt-4 flex flex-wrap items-end gap-2 border-t border-zinc-800 pt-4" onSubmit={(e) => { e.preventDefault(); addStock.mutate(); }}>
          <select required className={input} value={s.material_id} onChange={(e) => setS({ ...s, material_id: e.target.value })}>
            <option value="">Material…</option>
            {materials.map((x) => <option key={x.id} value={x.id}>{x.brand} {x.name}</option>)}
          </select>
          <input type="color" className="h-8 w-10 rounded bg-transparent" value={s.color_hex} onChange={(e) => setS({ ...s, color_hex: e.target.value })} />
          <input className={`${input} w-24`} type="number" min={0} value={s.initial_qty} onChange={(e) => setS({ ...s, initial_qty: Number(e.target.value) })} />
          <input className={input} placeholder="Location" value={s.location} onChange={(e) => setS({ ...s, location: e.target.value })} />
          <button className={btnPrimary} disabled={!s.material_id}>Add spool</button>
        </form>
      </Card>

      <Card title="Materials">
        {materials.length === 0 ? <Empty>No materials yet.</Empty> : (
          <ul className="divide-y divide-zinc-800 text-sm">
            {materials.map((x) => (
              <li key={x.id} className="flex items-center gap-3 py-2">
                <span className="font-medium">{x.brand} {x.name}</span><span className="text-zinc-400">{x.material_class}</span>
                <span className="text-xs text-zinc-500">{x.tech_type}</span>
                <button className={`${btn} ml-auto`} onClick={() => remove.mutate(`/materials/${x.id}`)}>Delete</button>
              </li>
            ))}
          </ul>
        )}
        <form className="mt-4 flex flex-wrap items-end gap-2 border-t border-zinc-800 pt-4" onSubmit={(e) => { e.preventDefault(); addMaterial.mutate(); }}>
          <input required className={input} placeholder="Brand" value={m.brand} onChange={(e) => setM({ ...m, brand: e.target.value })} />
          <input required className={input} placeholder="Name (e.g. PLA+)" value={m.name} onChange={(e) => setM({ ...m, name: e.target.value })} />
          <input required className={`${input} w-24`} placeholder="Class" value={m.material_class} onChange={(e) => setM({ ...m, material_class: e.target.value })} />
          <button className={btnPrimary}>Add material</button>
        </form>
      </Card>
    </div>
  );
}
