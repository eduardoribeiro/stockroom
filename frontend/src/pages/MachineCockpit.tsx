import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
import { api, put } from "../lib/api";
import { useLiveMachine } from "../lib/cockpit";
import type { BayView, Job, Machine, Material, MaterialCheckLine, StockItem } from "../lib/types";
import { BayPanel } from "../components/BayPanel";
import { Badge, Card, Empty, ProgressBar, Swatch, fmtEta, fmtTemp } from "../components/ui";

export default function MachineCockpit() {
  const { id } = useParams();
  const live = useLiveMachine(id);
  const { data: machine } = useQuery({ queryKey: ["machine", id], queryFn: () => api<Machine>(`/machines/${id}`) });
  const { data: jobs } = useQuery({ queryKey: ["jobs", id], queryFn: () => api<Job[]>(`/jobs?machine_id=${id}`) });
  const qc = useQueryClient();
  const { data: bays = [] } = useQuery({ queryKey: ["bays", id], queryFn: () => api<BayView[]>(`/machines/${id}/bays`), refetchInterval: 5_000 });
  const { data: stock = [] } = useQuery({ queryKey: ["stock"], queryFn: () => api<StockItem[]>("/stock-items"), refetchInterval: 10_000 });
  const { data: materials = [] } = useQuery({ queryKey: ["materials"], queryFn: () => api<Material[]>("/materials") });
  const assign = useMutation({
    mutationFn: (v: { unit: number; slot: number; stock: string | null }) => put(`/machines/${id}/bays/${v.unit}/${v.slot}`, { stock_item_id: v.stock }),
    onSuccess: () => { qc.invalidateQueries({ queryKey: ["bays", id] }); qc.invalidateQueries({ queryKey: ["material-check"] }); },
  });
  const assignments = Object.fromEntries(bays.map((b) => [`${b.unit_index}-${b.slot_index}`, b.assigned ?? undefined]));
  const assignedElsewhere = Object.fromEntries(bays.filter((b) => b.stock_item_id).map((b) => [b.stock_item_id!, `${b.unit_index}-${b.slot_index}`]));
  // Material check follows the job the machine reports as active, else the newest running/queued job.
  const job = jobs?.find((j) => j.id === live.job?.job_id) ?? jobs?.find((j) => ["running", "paused", "queued"].includes(j.state));
  const dbJob = jobs?.find((j) => j.name === live.job?.name && !j.ended_at) ?? jobs?.find((j) => j.name === live.job?.name);
  const { data: check } = useQuery({
    queryKey: ["material-check", job?.id, live.bays?.ts?.slice(0, 16)],
    queryFn: () => api<MaterialCheckLine[]>(`/jobs/${job!.id}/material-check`),
    enabled: !!job,
    refetchInterval: 10_000,
  });

  if (!machine) return <Empty>Loading…</Empty>;
  const t = live.telemetry;
  const state = live.connection?.status === "disconnected" ? "offline" : (t?.state ?? "offline");

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-3">
        <Link to="/" className="text-sm text-zinc-500 hover:text-white">← Fleet</Link>
        <h1 className="text-xl font-semibold">{machine.name}</h1>
        <Badge kind={state} />
        {live.connection?.message && <span className="text-xs text-zinc-500">{live.connection.message}</span>}
      </div>

      <div className="grid gap-4 lg:grid-cols-3">
        <Card title="Telemetry">
          <dl className="space-y-3 text-sm">
            {([["Nozzle", t?.nozzle], ["Bed", t?.bed], ["Chamber", t?.chamber]] as const).map(([label, v]) => (
              <div key={label} className="flex items-baseline justify-between">
                <dt className="text-zinc-500">{label}</dt>
                <dd className="text-lg tabular-nums">{fmtTemp(v)}</dd>
              </div>
            ))}
          </dl>
        </Card>

        <Card title="Active job">
          {live.job ? (
            <div className="space-y-2 text-sm">
              <div className="flex items-center justify-between"><span className="truncate font-medium">{live.job.name}</span><Badge kind={({ running: "printing", paused: "paused", completed: "ok", cancelled: "idle", failed: "error" } as Record<string, string>)[live.job.state] ?? "idle"}>{live.job.state}</Badge></div>
              <ProgressBar value={live.job.progress} />
              <div className="flex justify-between text-xs text-zinc-400">
                <span>{Math.round(live.job.progress * 100)}%</span>
                <span>Layer {live.job.layer ?? "—"}/{live.job.total_layers ?? "—"}</span>
                <span>ETA {fmtEta(live.job.eta_s)}</span>
              </div>
              {dbJob && <Consumption job={dbJob} stock={stock} materials={materials} />}
            </div>
          ) : <Empty>No active job</Empty>}
        </Card>

        <Card title="Material check" right={check && <Badge kind={check.every((c) => c.status === "ok") ? "ok" : "low"}>{check.every((c) => c.status === "ok") ? "ready" : "attention"}</Badge>}>
          {!job ? <Empty>No planned job</Empty> : !check ? <Empty>Checking…</Empty> : (
            <ul className="space-y-2 text-sm">
              {check.map((c, i) => (
                <li key={i} className="flex items-center gap-2">
                  <Swatch hex={c.planned.color_hex} />
                  <span className="w-10 text-zinc-400">{c.matched_slot ? `${c.matched_slot[0] + 1}.${c.matched_slot[1] + 1}` : "—"}</span>
                  <span className="flex-1 truncate text-zinc-300" title={c.message}>{c.planned.material_class} · need {c.planned.required_g.toFixed(0)} g{c.available_g != null && ` / have ${c.available_g.toFixed(0)} g`}</span>
                  <Badge kind={c.status} />
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>

      <Card title="Material bays">
        {live.bays ? (
          <BayPanel units={live.bays.units} active={live.job?.state === "running" || live.job?.state === "paused" ? live.job.active_slot : null}
            assignments={assignments} stock={stock} materials={materials} assignedElsewhere={assignedElsewhere}
            onAssign={(unit, slot, stockId) => assign.mutate({ unit, slot, stock: stockId })} />
        ) : <Empty>No bay data from this machine yet.</Empty>}
        {assign.error && <p className="mt-2 text-sm text-red-400">{assign.error.message}</p>}
      </Card>
    </div>
  );
}

/** What this print has taken from each spool so far, as booked by the consumption tracker. */
function Consumption({ job, stock, materials }: { job: Job; stock: StockItem[]; materials: Material[] }) {
  const mats = Object.fromEntries(materials.map((m) => [m.id, m]));
  const byStock = Object.fromEntries(stock.map((s) => [s.id, s]));
  const total = job.consumed.reduce((n, c) => n + c.grams, 0);
  return (
    <div className="mt-2 border-t border-zinc-800 pt-2 text-xs">
      <div className="mb-1 flex justify-between text-zinc-400"><span>Booked to spools</span><span className="tabular-nums">{total.toFixed(1)} g</span></div>
      <ul className="space-y-0.5">
        {job.consumed.map((c) => {
          const st = byStock[c.stock_item_id]; const m = st && mats[st.material_id];
          return <li key={`${c.stock_item_id}-${c.slot.join("-")}`} className="flex justify-between text-zinc-300"><span className="truncate">{m ? `${m.brand} ${m.name}` : c.stock_item_id}</span><span className="tabular-nums">{c.grams.toFixed(1)} g</span></li>;
        })}
      </ul>
      {job.unbooked_mm > 0 && <p className="mt-1 text-amber-400">⚠ {(job.unbooked_mm / 1000).toFixed(2)} m not booked (no spool assigned to the feeding slot, or tracking started mid-print).</p>}
    </div>
  );
}
