import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { NavLink, Navigate, Route, Routes } from "react-router-dom";
import { api, del, post } from "../lib/api";
import type { ApiToken, CreatedToken, Machine } from "../lib/types";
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
  const [f, setF] = useState({ name: "", adapter_kind: "mock", host: "", port: "7125", api_key: "" });
  const refresh = () => qc.invalidateQueries({ queryKey: ["machines"] });
  const add = useMutation({
    mutationFn: () => post("/machines", { name: f.name, adapter_kind: f.adapter_kind, connection: f.adapter_kind === "moonraker" ? { host: f.host, port: Number(f.port) || 7125, ...(f.api_key ? { api_key: f.api_key } : {}) } : {} }),
    onSuccess: () => { setF({ ...f, name: "" }); refresh(); },
  });
  const remove = useMutation({ mutationFn: (id: string) => del(`/machines/${id}`), onSuccess: refresh });
  return (
    <Card title="Machines">
      {machines.length === 0 ? <Empty>No machines.</Empty> : (
        <ul className="divide-y divide-zinc-800 text-sm">
          {machines.map((m) => (
            <li key={m.id} className="flex items-center gap-3 py-2">
              <span className="font-medium">{m.name}</span><span className="text-zinc-500">{m.adapter_kind}</span>
              <button className={`${btn} ml-auto`} onClick={() => confirm(`Delete ${m.name}?`) && remove.mutate(m.id)}>Delete</button>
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
        <button className={btnPrimary}>Add machine</button>
      </form>
      {add.error && <p className="mt-2 text-sm text-red-400">{String(add.error.message)}</p>}
    </Card>
  );
}

function Registry() {
  return <Card title="openmakerdb"><p className="text-sm text-zinc-400">Registry sync (import materials, machines and profiles from <code>dist/v1/fdm.json</code>) is planned. Imported records will carry their <code>provenance</code> and <code>registry_id</code>.</p></Card>;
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
