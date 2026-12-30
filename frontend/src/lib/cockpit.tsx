import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import type { BayState, CockpitEvent, ConnectionEvent, JobProgress, Telemetry } from "./types";

export interface LiveMachine {
  telemetry?: Telemetry;
  bays?: BayState;
  job?: JobProgress;
  connection?: ConnectionEvent;
}
interface Ctx { machines: Record<string, LiveMachine>; connected: boolean }
const CockpitCtx = createContext<Ctx>({ machines: {}, connected: false });

/** One shared WebSocket to /ws/cockpit with auto-reconnect; state is kept per machine. */
export function CockpitProvider({ children }: { children: ReactNode }) {
  const [machines, setMachines] = useState<Record<string, LiveMachine>>({});
  const [connected, setConnected] = useState(false);

  useEffect(() => {
    let ws: WebSocket | undefined;
    let timer: number | undefined;
    let stopped = false;
    let delay = 500;

    const open = () => {
      const proto = location.protocol === "https:" ? "wss" : "ws";
      ws = new WebSocket(`${proto}://${location.host}/ws/cockpit`);
      ws.onopen = () => { setConnected(true); delay = 500; };
      ws.onmessage = (m) => {
        const ev = JSON.parse(m.data) as CockpitEvent;
        setMachines((prev) => {
          const cur = prev[ev.machine_id] ?? {};
          const next: LiveMachine =
            ev.type === "telemetry" ? { ...cur, telemetry: ev }
            : ev.type === "bay_state" ? { ...cur, bays: ev }
            : ev.type === "job_progress" ? { ...cur, job: ev }
            : { ...cur, connection: ev };
          return { ...prev, [ev.machine_id]: next };
        });
      };
      ws.onclose = () => {
        setConnected(false);
        if (!stopped) { timer = window.setTimeout(open, delay); delay = Math.min(delay * 2, 10_000); }
      };
    };
    open();
    return () => { stopped = true; window.clearTimeout(timer); ws?.close(); };
  }, []);

  const value = useMemo(() => ({ machines, connected }), [machines, connected]);
  return <CockpitCtx.Provider value={value}>{children}</CockpitCtx.Provider>;
}

export const useCockpit = () => useContext(CockpitCtx);
export const useLiveMachine = (id: string | undefined): LiveMachine => useContext(CockpitCtx).machines[id ?? ""] ?? {};
