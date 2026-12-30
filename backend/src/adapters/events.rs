//! Normalized, adapter-agnostic events pushed to `/ws/cockpit`.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MachineState { Idle, Heating, Printing, Paused, Error, Offline }

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct Temp { pub current: f64, pub target: f64 }

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Telemetry {
    pub machine_id: String,
    pub state: MachineState,
    pub nozzle: Temp,
    pub bed: Temp,
    pub chamber: Option<Temp>,
    pub ts: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlotState { Empty, Loaded, Active, Error }

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BaySlot {
    pub slot_index: i64,
    pub state: SlotState,
    pub material_class: Option<String>,
    pub name: Option<String>,
    pub color_hex: Option<String>,
    pub remaining_g: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BayUnit {
    pub unit_index: i64,
    /// e.g. "CFS", "AMS"
    pub name: String,
    pub humidity_pct: Option<f64>,
    pub temp_c: Option<f64>,
    pub slots: Vec<BaySlot>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BayState {
    pub machine_id: String,
    pub units: Vec<BayUnit>,
    pub ts: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct JobProgress {
    pub machine_id: String,
    pub job_id: String,
    pub name: String,
    /// `running`, `paused`, or a final `completed` / `cancelled` / `failed`.
    pub state: String,
    /// 0.0..=1.0
    pub progress: f64,
    pub layer: Option<u32>,
    pub total_layers: Option<u32>,
    pub eta_s: Option<u64>,
    /// Cumulative filament extruded by this print, as reported by the printer (can drop on pull-back).
    pub filament_used_mm: Option<f64>,
    pub active_slot: Option<(i64, i64)>,
    pub ts: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus { Connecting, Connected, Disconnected }

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ConnectionEvent {
    pub machine_id: String,
    pub status: ConnectionStatus,
    pub message: Option<String>,
    pub ts: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CockpitEvent {
    Telemetry(Telemetry),
    BayState(BayState),
    JobProgress(JobProgress),
    Connection(ConnectionEvent),
}

impl CockpitEvent {
    pub fn machine_id(&self) -> &str {
        match self {
            Self::Telemetry(e) => &e.machine_id,
            Self::BayState(e) => &e.machine_id,
            Self::JobProgress(e) => &e.machine_id,
            Self::Connection(e) => &e.machine_id,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Telemetry(_) => "telemetry",
            Self::BayState(_) => "bay_state",
            Self::JobProgress(_) => "job_progress",
            Self::Connection(_) => "connection",
        }
    }
}

pub fn now() -> String { chrono::Utc::now().to_rfc3339() }

/// Synthetic bay-unit indices (real CFS/AMS units use 0..=3).
pub const TOOLHEAD_UNIT: i64 = 254;
pub const EXTERNAL_UNIT: i64 = 255;
