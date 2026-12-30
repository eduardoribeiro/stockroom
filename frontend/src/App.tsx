import { NavLink, Navigate, Route, Routes } from "react-router-dom";
import { useCockpit } from "./lib/cockpit";
import FleetOverview from "./pages/FleetOverview";
import MachineCockpit from "./pages/MachineCockpit";
import Inventory from "./pages/Inventory";
import Profiles from "./pages/Profiles";
import Settings from "./pages/Settings";

const nav = [
  { to: "/", label: "Cockpit", end: false },
  { to: "/inventory", label: "Inventory" },
  { to: "/profiles", label: "Profiles" },
  { to: "/settings", label: "Settings" },
];

export default function App() {
  const { connected } = useCockpit();
  return (
    <div className="mx-auto flex min-h-screen max-w-6xl flex-col px-4">
      <header className="flex items-center gap-6 border-b border-zinc-800 py-3">
        <span className="text-lg font-bold tracking-tight">Stockroom</span>
        <nav className="flex gap-1">
          {nav.map((n) => (
            <NavLink key={n.to} to={n.to} end={n.to === "/"}
              className={({ isActive }) => `rounded-md px-3 py-1.5 text-sm ${isActive ? "bg-zinc-800 text-white" : "text-zinc-400 hover:text-white"}`}>
              {n.label}
            </NavLink>
          ))}
        </nav>
        <span className={`ml-auto text-xs ${connected ? "text-emerald-400" : "text-zinc-500"}`}>● {connected ? "live" : "offline"}</span>
      </header>
      <main className="flex-1 py-6">
        <Routes>
          <Route path="/" element={<FleetOverview />} />
          <Route path="/machines/:id" element={<MachineCockpit />} />
          <Route path="/inventory" element={<Inventory />} />
          <Route path="/profiles" element={<Profiles />} />
          <Route path="/settings/*" element={<Settings />} />
          <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
      </main>
    </div>
  );
}
