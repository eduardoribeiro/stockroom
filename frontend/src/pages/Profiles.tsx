import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import type { Machine, Material, Profile } from "../lib/types";
import { Card, Empty } from "../components/ui";

const describeTarget = (p: Profile, machines: Record<string, Machine>) =>
  p.machine_id ? `Machine: ${machines[p.machine_id]?.name ?? p.machine_id}`
  : `Any machine where ${Object.entries(p.machine_match ?? {}).map(([k, v]) => `${k}=${Array.isArray(v) ? v.join("|") : typeof v === "object" ? JSON.stringify(v) : v}`).join(", ")}`;

const describeEnv = (e: Profile["environment"]) =>
  Object.entries(e).map(([k, v]) => `${k.replace(/_/g, " ")}: ${typeof v === "object" ? [v.min, v.max].map((x) => x ?? "…").join("–") : String(v)}`).join(" · ");

export default function Profiles() {
  const { data: profiles = [] } = useQuery({ queryKey: ["profiles"], queryFn: () => api<Profile[]>("/profiles") });
  const { data: materials = [] } = useQuery({ queryKey: ["materials"], queryFn: () => api<Material[]>("/materials") });
  const { data: machines = [] } = useQuery({ queryKey: ["machines"], queryFn: () => api<Machine[]>("/machines") });
  const mats = Object.fromEntries(materials.map((m) => [m.id, m]));
  const macs = Object.fromEntries(machines.map((m) => [m.id, m]));
  if (!profiles.length) return <Empty>No profiles yet. Profiles link a material to a machine (or a machine capability filter) plus environment conditions.</Empty>;
  return (
    <div className="grid gap-4 md:grid-cols-2">
      {profiles.map((p) => (
        <Card key={p.id} title={p.name} right={<span className="text-xs text-zinc-500">{p.source}</span>}>
          <p className="text-sm text-zinc-300">{mats[p.material_id] ? `${mats[p.material_id].brand} ${mats[p.material_id].name}` : p.material_id}</p>
          <p className="text-xs text-zinc-500">{describeTarget(p, macs)}</p>
          {Object.keys(p.environment).length > 0 && <p className="mt-1 text-xs text-sky-300">{describeEnv(p.environment)}</p>}
          <dl className="mt-3 grid grid-cols-2 gap-x-4 gap-y-1 text-sm">
            {Object.entries(p.settings).map(([k, v]) => (
              <div key={k} className="flex justify-between"><dt className="text-zinc-500">{k.replace(/_/g, " ")}</dt><dd className="tabular-nums">{String(v)}</dd></div>
            ))}
          </dl>
        </Card>
      ))}
    </div>
  );
}
