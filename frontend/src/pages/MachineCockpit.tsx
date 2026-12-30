import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
import { api } from "../lib/api";
import { useLiveMachine } from "../lib/cockpit";
import type { Job, Machine, MaterialCheckLine } from "../lib/types";
import { BayPanel } from "../components/BayPanel";
import { Badge, Card, Empty, ProgressBar, Swatch, fmtEta, fmtTemp } from "../components/ui";

export default function MachineCockpit() {
  const { id } = useParams();
  const live = useLiveMachine(id);
  const { data: machine } = useQuery({ queryKey: ["machine", id], queryFn: () => api<Machine>(`/machines/${id}`) });
  const { data: jobs } = useQuery({ queryKey: ["jobs", id], queryFn: () => api<Job[]>(`/jobs?machine_id=${id}`) });
  // Material check follows the job the machine reports as active, else the newest running/queued job.
  const job = jobs?.find((j) => j.id === live.job?.job_id) ?? jobs?.find((j) => ["running", "queued"].includes(j.state));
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
              <div className="flex items-center justify-between"><span className="truncate font-medium">{live.job.name}</span><Badge kind={live.job.state === "running" ? "printing" : "paused"}>{live.job.state}</Badge></div>
              <ProgressBar value={live.job.progress} />
              <div className="flex justify-between text-xs text-zinc-400">
                <span>{Math.round(live.job.progress * 100)}%</span>
                <span>Layer {live.job.layer ?? "—"}/{live.job.total_layers ?? "—"}</span>
                <span>ETA {fmtEta(live.job.eta_s)}</span>
              </div>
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
        {live.bays ? <BayPanel units={live.bays.units} active={live.job?.active_slot} /> : <Empty>No bay data from this machine yet.</Empty>}
      </Card>
    </div>
  );
}
