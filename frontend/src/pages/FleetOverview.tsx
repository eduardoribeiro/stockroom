import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { api } from "../lib/api";
import { useCockpit } from "../lib/cockpit";
import type { Machine } from "../lib/types";
import { Badge, Card, Empty, ProgressBar, Swatch, fmtEta, fmtTemp } from "../components/ui";

export default function FleetOverview() {
  const { data: machines, isLoading } = useQuery({ queryKey: ["machines"], queryFn: () => api<Machine[]>("/machines") });
  const { machines: live } = useCockpit();
  if (isLoading) return <Empty>Loading…</Empty>;
  if (!machines?.length) return <Empty>No machines yet. Add one under Settings → Machines.</Empty>;
  return (
    <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
      {machines.map((m) => {
        const l = live[m.id] ?? {};
        const state = l.connection?.status === "disconnected" ? "offline" : (l.telemetry?.state ?? "offline");
        return (
          <Link key={m.id} to={`/machines/${m.id}`} className="block transition hover:opacity-90">
            <Card title={m.name} right={<Badge kind={state} />}>
              <dl className="grid grid-cols-3 gap-2 text-sm">
                <div><dt className="text-xs text-zinc-500">Nozzle</dt><dd className="tabular-nums">{fmtTemp(l.telemetry?.nozzle)}</dd></div>
                <div><dt className="text-xs text-zinc-500">Bed</dt><dd className="tabular-nums">{fmtTemp(l.telemetry?.bed)}</dd></div>
                <div><dt className="text-xs text-zinc-500">Chamber</dt><dd className="tabular-nums">{fmtTemp(l.telemetry?.chamber)}</dd></div>
              </dl>
              {l.job && (
                <div className="mt-3">
                  <div className="mb-1 flex justify-between text-xs text-zinc-400"><span className="truncate">{l.job.name}</span><span>{Math.round(l.job.progress * 100)}% · {fmtEta(l.job.eta_s)}</span></div>
                  <ProgressBar value={l.job.progress} />
                </div>
              )}
              {l.bays && (
                <div className="mt-3 flex flex-wrap gap-1.5">
                  {l.bays.units.flatMap((u) => u.slots.map((s) => (
                    <span key={`${u.unit_index}-${s.slot_index}`} title={s.name ?? "empty"} className={s.state === "active" ? "rounded-full ring-2 ring-emerald-400" : ""}><Swatch hex={s.color_hex} /></span>
                  )))}
                </div>
              )}
            </Card>
          </Link>
        );
      })}
    </div>
  );
}
