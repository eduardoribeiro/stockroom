// Mirrors the backend OpenAPI schema (/api/openapi.json). Keep in sync when the API changes.
export type TechType = "fdm" | "sla" | "laser" | "plotter" | "cnc";
export type Json = Record<string, any>;

export interface Material { id: string; tech_type: TechType; material_class: string; brand: string; name: string; specs: Json; registry_id: string | null; provenance: Json | null }
export interface StockItem { id: string; material_id: string; tech_type: TechType; variant: Json; unit: string; initial_qty: number; remaining_qty: number; location: string | null; status: string; lot: string | null }
export interface Machine { id: string; tech_type: TechType; name: string; adapter_kind: string; connection: Json; capabilities: Json; registry_id: string | null }
export interface PlannedMaterial { slot: [number, number] | null; material_class: string; color_hex: string | null; required_g: number }
export interface ConsumedEntry { stock_item_id: string; slot: [number, number]; grams: number; mm: number }
export interface Job { id: string; machine_id: string; name: string; state: string; progress: number; planned_materials: PlannedMaterial[]; consumed: ConsumedEntry[]; unbooked_mm: number; started_at: string | null; ended_at: string | null }
export interface Profile { id: string; tech_type: TechType; name: string; material_id: string; machine_id: string | null; machine_match: Json | null; environment: Json; settings: Json; source: "local" | "registry" }
export interface ApiToken { id: string; name: string; prefix: string; created_at: string; last_used_at: string | null }
export interface CreatedToken extends ApiToken { secret: string }
export type CheckStatus = "ok" | "low" | "mismatch" | "missing";
export interface MaterialCheckLine { planned: PlannedMaterial; status: CheckStatus; matched_slot: [number, number] | null; available_g: number | null; message: string }

// ---- live events (/ws/cockpit) ----
export type MachineState = "idle" | "heating" | "printing" | "paused" | "error" | "offline";
export interface Temp { current: number; target: number }
export interface Telemetry { type: "telemetry"; machine_id: string; state: MachineState; nozzle: Temp; bed: Temp; chamber: Temp | null; ts: string }
export interface BaySlot { slot_index: number; state: "empty" | "loaded" | "active" | "error"; material_class: string | null; name: string | null; color_hex: string | null; remaining_g: number | null }
export interface BayUnit { unit_index: number; name: string; humidity_pct: number | null; temp_c: number | null; slots: BaySlot[] }
export interface BayState { type: "bay_state"; machine_id: string; units: BayUnit[]; ts: string }
export interface JobProgress { type: "job_progress"; machine_id: string; job_id: string; name: string; state: string; progress: number; layer: number | null; total_layers: number | null; eta_s: number | null; active_slot: [number, number] | null; ts: string }
export interface ConnectionEvent { type: "connection"; machine_id: string; status: "connecting" | "connected" | "disconnected"; message: string | null; ts: string }
export type CockpitEvent = Telemetry | BayState | JobProgress | ConnectionEvent;

export interface AssignedStock { stock_item_id: string; material_id: string; material_name: string; material_class: string; color_hex: string | null; remaining_qty: number; initial_qty: number; unit: string }
export interface BayView { id: string; machine_id: string; unit_index: number; slot_index: number; stock_item_id: string | null; state: string; assigned: AssignedStock | null }
export interface RegistryMachine { id: string; name: string; brand: string }
export interface RegistryStatus { url: string; snapshot: { source: string; sha256: string; fetched_at: string; counts: Record<string, number> } | null; machines: RegistryMachine[] }
export interface ImportReport { materials_created: number; materials_updated: number; profiles_created: number; profiles_updated: number; skipped: { kind: string; id: string; reason: string }[] }
export interface SlicerCandidate { file: string; name: string; base: string }
