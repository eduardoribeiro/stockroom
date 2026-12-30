import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { NavLink, Navigate, Route, Routes } from "react-router-dom";
import { api, del, patch, post } from "../lib/api";
import type { ApiToken, CreatedToken, ImportReport, Machine, RegistryStatus, SlicerCandidate } from "../lib/types";
import { Card, Empty, btn, btnPrimary, input } from "../components/ui";

const tabs = [
  { to: "general", label: "General" },
  { to: "machines", label: "Machines" },
  { to: "registry", label: "Registry" },
  { to: "developer", label: "Developer" },
];

export default function Settings() {
  return (
    <div className="space-y-4">
      <nav className="flex gap-1 border-b border-zinc-800">
        {tabs.map((t) => (
          <NavLink key={t.to} to={`/settings/${t.to}`}
            className={({ isActive }) => `-mb-px border-b-2 px-3 py-2 text-sm ${isActive ? "border-emerald-500 text-white" : "border-transparent text-zinc-400 hover:text-white"}`}>
            {t.label}
          </NavLink>
        ))}
      </nav>
      <Routes>
        <Route index element={<Navigate to="general" replace />} />
        <Route path="general" element={<General />} />
        <Route path="machines" element={<Machines />} />
        <Route path="registry" element={<Registry />} />
        <Route path="developer" element={<Developer />} />
      </Routes>
    </div>
  );
}

function General() {
  const { data } = useQuery({ queryKey: ["health"], queryFn: () => api<{ status: string; version: string }>("/health") });
  return <Card title="About"><p className="text-sm text-zinc-300">Stockroom {data?.version ?? "…"} — status: {data?.status ?? "…"}</p></Card>;
}

function Machines() {
  const qc = useQueryClient();
  const { data: machines = [] } = useQuery({ queryKey: ["machines"], queryFn: () => api<Machine[]>("/machines") });
  const { data: registry } = useQuery({ queryKey: ["registry"], queryFn: () => api<RegistryStatus>("/registry") });
  const models = registry?.machines ?? [];
  const [f, setF] = useState({ name: "", adapter_kind: "mock", host: "", port: "7125", api_key: "", registry_id: "" });
  const refresh = () => qc.invalidateQueries({ queryKey: ["machines"] });
  const add = useMutation({
    mutationFn: () => post("/machines", { name: f.name, adapter_kind: f.adapter_kind, ...(f.registry_id ? { registry_id: f.registry_id } : {}), connection: f.adapter_kind === "moonraker" ? { host: f.host, port: Number(f.port) || 7125, ...(f.api_key ? { api_key: f.api_key } : {}) } : {} }),
    onSuccess: () => { setF({ ...f, name: "" }); refresh(); qc.invalidateQueries({ queryKey: ["profiles"] }); },
  });
  const link = useMutation({
    mutationFn: (v: { id: string; registry_id: string | null }) => patch(`/machines/${v.id}/registry`, { registry_id: v.registry_id }),
    onSuccess: () => { refresh(); qc.invalidateQueries({ queryKey: ["profiles"] }); },
  });
  const remove = useMutation({ mutationFn: (id: string) => del(`/machines/${id}`), onSuccess: refresh });
  return (
    <Card title="Machines">
      {machines.length === 0 ? <Empty>No machines.</Empty> : (
        <ul className="divide-y divide-zinc-800 text-sm">
          {machines.map((m) => (
            <li key={m.id} className="flex items-center gap-3 py-2">
              <span className="font-medium">{m.name}</span><span className="text-zinc-500">{m.adapter_kind}</span>
              <select aria-label={`Registry model for ${m.name}`} className={`${input} ml-auto`} disabled={!models.length && !m.registry_id}
                value={m.registry_id ?? ""} onChange={(e) => link.mutate({ id: m.id, registry_id: e.target.value || null })}>
                <option value="">{models.length || m.registry_id ? "No registry model" : "Import the registry to pick a model"}</option>
                {m.registry_id && !models.some((x) => x.id === m.registry_id) && <option value={m.registry_id}>{m.registry_id}</option>}
                {models.map((x) => <option key={x.id} value={x.id}>{x.brand} {x.name}</option>)}
              </select>
              <button className={btn} onClick={() => confirm(`Delete ${m.name}?`) && remove.mutate(m.id)}>Delete</button>
            </li>
          ))}
        </ul>
      )}
      <form className="mt-4 flex flex-wrap items-end gap-2 border-t border-zinc-800 pt-4" onSubmit={(e) => { e.preventDefault(); add.mutate(); }}>
        <input required className={input} placeholder="Name" value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
        <select className={input} value={f.adapter_kind} onChange={(e) => setF({ ...f, adapter_kind: e.target.value })}>
          <option value="mock">Mock (demo)</option><option value="moonraker">Moonraker / Klipper</option>
        </select>
        {f.adapter_kind === "moonraker" && (<>
          <input required className={input} placeholder="Host or IP" value={f.host} onChange={(e) => setF({ ...f, host: e.target.value })} />
          <input className={`${input} w-20`} placeholder="Port" inputMode="numeric" value={f.port} onChange={(e) => setF({ ...f, port: e.target.value })} />
          <input className={input} type="password" autoComplete="off" placeholder="API key (optional)" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} />
        </>)}
        {models.length > 0 && (
          <select aria-label="Registry model" className={input} value={f.registry_id} onChange={(e) => setF({ ...f, registry_id: e.target.value })}>
            <option value="">No registry model</option>
            {models.map((x) => <option key={x.id} value={x.id}>{x.brand} {x.name}</option>)}
          </select>
        )}
        <button className={btnPrimary}>Add machine</button>
      </form>
      {(add.error || link.error) && <p className="mt-2 text-sm text-red-400">{String((add.error ?? link.error)!.message)}</p>}
    </Card>
  );
}

function Registry() {
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ["registry"], queryFn: () => api<RegistryStatus>("/registry") });
  const { data: machines = [] } = useQuery({ queryKey: ["machines"], queryFn: () => api<Machine[]>("/machines") });
  const [report, setReport] = useState<ImportReport | null>(null);
  const done = (r: ImportReport) => {
    setReport(r);
    for (const k of ["registry", "materials", "profiles", "machines"]) qc.invalidateQueries({ queryKey: [k] });
  };
  const sync = useMutation({ mutationFn: () => post<ImportReport>("/registry/sync", {}), onSuccess: done });
  const upload = useMutation({
    mutationFn: async (file: File) => {
      let bundle: unknown;
      try { bundle = JSON.parse(await file.text()); } catch { throw new Error("That file is not valid JSON."); }
      return post<ImportReport>("/registry/import", bundle);
    },
    onSuccess: done,
  });
  const err = sync.error ?? upload.error;
  const snap = data?.snapshot;
  return (
    <div className="space-y-4">
      <Card title="openmakerdb">
        <p className="text-sm text-zinc-400">Imports materials and profiles from the community registry. Registry machine models are not added as machines: link your own machines to a model under Settings → Machines to attach its profiles. Importing again updates registry records in place; local records are never touched.</p>
        <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
          <dt className="text-zinc-500">Source</dt><dd className="break-all"><code>{data?.url ?? "…"}</code></dd>
          <dt className="text-zinc-500">Last import</dt>
          <dd>{snap ? `${new Date(snap.fetched_at).toLocaleString()} from ${snap.source === "upload" ? "an uploaded file" : snap.source} — ${snap.counts.materials} materials, ${snap.counts.machines} machines, ${snap.counts.profiles} profiles` : "never"}</dd>
          {snap && (<><dt className="text-zinc-500">SHA-256</dt><dd className="break-all"><code className="text-xs text-zinc-400">{snap.sha256}</code></dd></>)}
        </dl>
        <div className="mt-4 flex flex-wrap items-center gap-2 border-t border-zinc-800 pt-4">
          <button className={btnPrimary} disabled={sync.isPending} onClick={() => sync.mutate()}>{sync.isPending ? "Syncing…" : "Sync from registry"}</button>
          <label className={`${btn} cursor-pointer`}>
            {upload.isPending ? "Importing…" : "Import fdm.json…"}
            <input type="file" accept="application/json,.json" className="sr-only" onChange={(e) => { const f = e.target.files?.[0]; if (f) upload.mutate(f); e.target.value = ""; }} />
          </label>
          <span className="text-xs text-zinc-500">Sync checks the download against the registry's published SHA-256. Use the file import when this server has no internet access.</span>
        </div>
        {err && <p className="mt-3 text-sm text-red-400">{err.message}</p>}
      </Card>
      <SlicerProfiles machines={machines} models={data?.machines ?? []} onDone={done} />
      {report && (
        <Card title="Import result">
          <p className="text-sm text-zinc-300">Materials: {report.materials_created} added, {report.materials_updated} updated. Profiles: {report.profiles_created} added, {report.profiles_updated} updated.</p>
          {report.skipped.length > 0 && (
            <details className="mt-3 text-sm" open={report.skipped.length <= 5}>
              <summary className="cursor-pointer text-zinc-400">{report.skipped.length} skipped</summary>
              <ul className="mt-2 space-y-1 text-zinc-400">{report.skipped.map((s) => <li key={`${s.kind}:${s.id}`}><code>{s.id}</code> — {s.reason}</li>)}</ul>
            </details>
          )}
        </Card>
      )}
    </div>
  );
}

/** Per-printer filament profiles from OrcaSlicer, via SimplyPrint's slicer-profiles-db. */
function SlicerProfiles({ machines, models, onDone }: { machines: Machine[]; models: { id: string; name: string }[]; onDone: (r: ImportReport) => void }) {
  const [machineId, setMachineId] = useState("");
  const [vendor, setVendor] = useState("Creality");
  const [printer, setPrinter] = useState("");
  const [found, setFound] = useState<SlicerCandidate[] | null>(null);
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const pick = (id: string) => {
    setMachineId(id); setFound(null);
    const m = machines.find((x) => x.id === id);
    // The linked registry model's name is the best guess at the slicer's printer name; fall back to the machine's own.
    if (m) setPrinter(models.find((x) => x.id === m.registry_id)?.name ?? m.name);
  };
  const search = useMutation({
    mutationFn: () => post<SlicerCandidate[]>("/slicer-profiles/search", { vendor, printer }),
    onSuccess: (list) => { setFound(list); setChosen(new Set(list.map((c) => c.file))); },
  });
  const run = useMutation({
    mutationFn: () => post<ImportReport>("/slicer-profiles/import", { machine_id: machineId, vendor, printer, files: [...chosen] }),
    onSuccess: onDone,
  });
  const toggle = (f: string) => setChosen((c) => { const n = new Set(c); if (!n.delete(f)) n.add(f); return n; });
  const err = search.error ?? run.error;
  return (
    <Card title="Slicer profiles (OrcaSlicer)">
      <p className="text-sm text-zinc-400">Imports a printer's filament profiles (temperatures, fan, flow, pressure advance) from SimplyPrint's <code>slicer-profiles-db</code>, taken from OrcaSlicer's profiles. They are added to the machine you pick. Re-importing updates them in place.</p>
      <p className="mt-2 text-xs text-zinc-500">Licence: OrcaSlicer's profiles are AGPL-3.0; the SimplyPrint repository states no licence of its own. This data is never added to the openmakerdb registry.</p>
      <form className="mt-4 flex flex-wrap items-end gap-2 border-t border-zinc-800 pt-4" onSubmit={(e) => { e.preventDefault(); search.mutate(); }}>
        <select required aria-label="Machine" className={input} value={machineId} onChange={(e) => pick(e.target.value)}>
          <option value="">Machine…</option>
          {machines.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}
        </select>
        <input required aria-label="Vendor" className={`${input} w-32`} placeholder="Vendor" value={vendor} onChange={(e) => { setVendor(e.target.value); setFound(null); }} />
        <input required aria-label="Printer name in the slicer" className={input} placeholder="Printer, e.g. K2 Plus" value={printer} onChange={(e) => { setPrinter(e.target.value); setFound(null); }} />
        <button className={btn} disabled={search.isPending || !machineId}>{search.isPending ? "Searching…" : "Find profiles"}</button>
      </form>
      {err && <p className="mt-3 text-sm text-red-400">{err.message}</p>}
      {found && (found.length === 0 ? <p className="mt-3 text-sm text-zinc-400">No profiles for "{printer}". The slicer's printer name must match exactly, e.g. "K2 Plus" or "K1C".</p> : (
        <div className="mt-3">
          <div className="flex items-center gap-2 text-sm text-zinc-400">
            <span>{chosen.size} of {found.length} selected</span>
            <button className="text-emerald-400 hover:underline" onClick={() => setChosen(new Set(found.map((c) => c.file)))}>all</button>
            <button className="text-emerald-400 hover:underline" onClick={() => setChosen(new Set())}>none</button>
          </div>
          <ul className="mt-2 grid max-h-64 grid-cols-1 gap-x-4 overflow-auto text-sm sm:grid-cols-2">
            {found.map((c) => (
              <li key={c.file}><label className="flex items-center gap-2 py-0.5"><input type="checkbox" checked={chosen.has(c.file)} onChange={() => toggle(c.file)} />{c.name}</label></li>
            ))}
          </ul>
          <button className={`${btnPrimary} mt-3`} disabled={run.isPending || chosen.size === 0} onClick={() => run.mutate()}>{run.isPending ? "Importing…" : `Import ${chosen.size} profile${chosen.size === 1 ? "" : "s"}`}</button>
        </div>
      ))}
    </Card>
  );
}

/** Developer: API tokens + OpenAPI docs, grouped under a single tab. */
function Developer() {
  const qc = useQueryClient();
  const { data: tokens = [] } = useQuery({ queryKey: ["tokens"], queryFn: () => api<ApiToken[]>("/tokens") });
  const [name, setName] = useState("");
  const [created, setCreated] = useState<CreatedToken | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["tokens"] });
  const add = useMutation({ mutationFn: () => post<CreatedToken>("/tokens", { name }), onSuccess: (t) => { setCreated(t); setName(""); refresh(); } });
  const remove = useMutation({ mutationFn: (id: string) => del(`/tokens/${id}`), onSuccess: refresh });
  return (
    <div className="space-y-4">
      <Card title="API tokens">
        {created && (
          <div className="mb-3 rounded-md border border-emerald-600 bg-emerald-600/10 p-3 text-sm">
            Copy your token now — it won't be shown again:
            <code className="mt-1 block break-all text-emerald-300">{created.secret}</code>
          </div>
        )}
        {tokens.length === 0 ? <Empty>No tokens.</Empty> : (
          <ul className="divide-y divide-zinc-800 text-sm">
            {tokens.map((t) => (
              <li key={t.id} className="flex items-center gap-3 py-2">
                <span className="font-medium">{t.name}</span><code className="text-zinc-500">{t.prefix}…</code>
                <span className="text-xs text-zinc-500">{t.last_used_at ? `used ${new Date(t.last_used_at).toLocaleString()}` : "never used"}</span>
                <button className={`${btn} ml-auto`} onClick={() => remove.mutate(t.id)}>Revoke</button>
              </li>
            ))}
          </ul>
        )}
        <form className="mt-4 flex gap-2 border-t border-zinc-800 pt-4" onSubmit={(e) => { e.preventDefault(); add.mutate(); }}>
          <input required className={input} placeholder="Token name" value={name} onChange={(e) => setName(e.target.value)} />
          <button className={btnPrimary}>Create token</button>
        </form>
      </Card>
      <Card title="API documentation" right={<a className="text-xs text-emerald-400 hover:underline" href="/api/docs" target="_blank" rel="noreferrer">Open in new tab ↗</a>}>
        <iframe title="OpenAPI docs" src="/api/docs/" className="h-[600px] w-full rounded-md border border-zinc-800 bg-white" />
      </Card>
    </div>
  );
}
