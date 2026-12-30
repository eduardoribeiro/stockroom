//! Deterministic simulated printer with a 4-slot CFS, for UI development.
use std::time::Duration;

use async_trait::async_trait;

use super::*;

/// (name, material_class, color_hex, initial_remaining_g)
pub const DEMO_SLOTS: [(&str, &str, &str, f64); 4] = [
    ("eSUN PLA+ Black", "PLA", "#1A1A1A", 820.0),
    ("eSUN PLA+ White", "PLA", "#F2F2F2", 140.0),
    ("Generic PETG Blue", "PETG", "#2F6FDE", 610.0),
    ("Generic TPU Orange", "TPU", "#F28C28", 305.0),
];
pub const DEMO_JOB_ID: &str = "mock-job";
const TOTAL_LAYERS: u32 = 480;
const TICK: Duration = Duration::from_millis(1000);

pub struct MockAdapter;

fn approach(cur: f64, target: f64, rate: f64) -> f64 { cur + (target - cur) * rate }

#[async_trait]
impl PrinterAdapter for MockAdapter {
    fn kind(&self) -> &'static str { "mock" }

    async fn run(&self, machine_id: &str, sink: &EventSink) -> Result<(), AdapterError> {
        let id = machine_id.to_owned();
        sink.emit(CockpitEvent::Connection(ConnectionEvent { machine_id: id.clone(), status: ConnectionStatus::Connected, message: None, ts: now() }));
        let (mut nozzle, mut bed, mut chamber) = (24.0_f64, 24.0_f64, 24.0_f64);
        let mut progress = 0.0_f64;
        let mut remaining: Vec<f64> = DEMO_SLOTS.iter().map(|s| s.3).collect();
        let mut tick = 0u64;
        loop {
            tick += 1;
            let heating = nozzle < 210.0 || bed < 53.0;
            let state = if heating { MachineState::Heating } else { MachineState::Printing };
            nozzle = approach(nozzle, 215.0, 0.12);
            bed = approach(bed, 55.0, 0.08);
            chamber = approach(chamber, 38.0, 0.02);
            // active slot rotates every ~25% of the job (multi-colour demo)
            let active = ((progress * 4.0) as usize).min(3);
            if !heating {
                progress += 0.004;
                remaining[active] = (remaining[active] - 0.35).max(0.0);
                if progress >= 1.0 {
                    progress = 0.0;
                    remaining = DEMO_SLOTS.iter().map(|s| s.3).collect();
                }
            }
            let ts = now();
            sink.emit(CockpitEvent::Telemetry(Telemetry {
                machine_id: id.clone(), state,
                nozzle: Temp { current: round1(nozzle), target: 215.0 },
                bed: Temp { current: round1(bed), target: 55.0 },
                chamber: Some(Temp { current: round1(chamber), target: 38.0 }),
                ts: ts.clone(),
            }));
            sink.emit(CockpitEvent::JobProgress(JobProgress {
                machine_id: id.clone(), job_id: DEMO_JOB_ID.into(), name: "benchy_multicolor.gcode".into(),
                state: if heating { "paused".into() } else { "running".into() },
                progress: (progress * 1000.0).round() / 1000.0,
                layer: Some((progress * TOTAL_LAYERS as f64) as u32), total_layers: Some(TOTAL_LAYERS),
                eta_s: Some(((1.0 - progress) / 0.004) as u64), active_slot: Some((0, active as i64)), ts: ts.clone(),
            }));
            sink.emit(CockpitEvent::BayState(BayState {
                machine_id: id.clone(), ts,
                units: vec![BayUnit {
                    unit_index: 0, name: "CFS".into(),
                    slots: DEMO_SLOTS.iter().enumerate().map(|(i, s)| BaySlot {
                        slot_index: i as i64,
                        state: if i == active && !heating { SlotState::Active } else { SlotState::Loaded },
                        material_class: Some(s.1.into()), name: Some(s.0.into()), color_hex: Some(s.2.into()),
                        remaining_g: Some(round1(remaining[i])),
                    }).collect(),
                }],
            }));
            let _ = tick;
            tokio::time::sleep(TICK).await;
        }
    }

    async fn send_command(&self, _id: &str, _cmd: Command) -> Result<(), AdapterError> { Ok(()) }
}

fn round1(v: f64) -> f64 { (v * 10.0).round() / 10.0 }
