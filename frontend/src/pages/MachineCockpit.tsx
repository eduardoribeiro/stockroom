import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link, useParams } from "react-router-dom";
import { api, post, put } from "../lib/api";
import { useLiveMachine } from "../lib/cockpit";
import type { BayView, Job, Machine, Material, MaterialCheckLine, StockItem } from "../lib/types";
import { BayPanel } from "../components/BayPanel";
import { Badge, Card, Empty, ProgressBar, Swatch, btn, fmtEta, fmtTemp } from "../components/ui";

type Action = "pause" | "resume" | "cancel";
/** Job states that show a command has taken effect. */
const EXPECTED: Record<Action, string[]> = { pause: ["paused", "cancelled", "failed", "completed"], resume: ["running", "cancelled", "failed", "completed"], cancel: ["cancelled", "failed", "completed"] };

function JobControls({ state, pending, busy, onSend }: { state: string; pending: Action | null; busy: boolean; onSend: (a: Action) => void }) {
  const active = state === "running" || state === "paused";
  if (!active && !pending) return null;
  const off = busy || pending !== null;
  return (
    <div className="flex items-center gap-2 pt-1">
      {state === "running" && <button className={btn} disabled={off} onClick={() => onSend("pause")}>Pause</button>}
      {state === "paused" && <button className={btn} disabled={off} onClick={() => onSend("resume")}>Resume</button>}
      {active && <button className={`${btn} text-red-300`} disabled={off} onClick={() => onSend("cancel")}>Cancel print</button>}
      {pending && <span className="text-xs text-amber-300">Sent {pending}; waiting for the printer…</span>}
    </div>
  );
}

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
  const [pending, setPending] = useState<{ action: Action; since: number } | null>(null);
  const command = useMutation({
    mutationFn: (action: Action) => post(`/machines/${id}/commands`, { action }),
    onMutate: (action) => setPending({ action, since: Date.now() }),
    onError: () => setPending(null),
  });
  // The request returns as soon as the command is queued; the printer may take about a minute (SparkX i7).
  // Keep showing "waiting" until the job reaches the state the command should produce.
  const jobState = live.job?.state;
  useEffect(() => {
    if (!pending || !jobState) return;
    if (EXPECTED[pending.action].includes(jobState)) setPending(null);
  }, [jobState, pending]);
  useEffect(() => {
    if (!pending) return;
    const t = setTimeout(() => setPending(null), 120_000);
    return () => clearTimeout(t);
  }, [pending]);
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
              <JobControls state={live.job.state} pending={pending?.action ?? null} busy={command.isPending}
                onSend={(a) => {
                  if (a === "cancel" && !confirm(`Cancel "${live.job!.name}"? The print stops and cannot be resumed.`)) return;
                  command.mutate(a);
                }} />
              {command.error && <p className="text-xs text-red-400">{command.error.message}</p>}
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
