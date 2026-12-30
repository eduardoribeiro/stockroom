//! Deterministic simulated printer with a 4-slot CFS, for UI development and tests.
//! It behaves like a real Creality printer: the filament counter drops by ~36 mm just before a
//! tray swap, every tray reads "not active" for a few ticks while the next one loads, and the
//! job ends with a final `completed` event.
use std::{sync::atomic::{AtomicBool, Ordering}, time::Duration};

use async_trait::async_trait;

use super::*;

/// (name, material_class, color_hex, initial_stock_g) — the demo seed uses these too.
pub const DEMO_SLOTS: [(&str, &str, &str, f64); 4] = [
    ("eSUN PLA+ Black", "PLA", "#1A1A1A", 820.0),
    ("eSUN PLA+ White", "PLA", "#F2F2F2", 540.0),
    ("Generic PETG Blue", "PETG", "#2F6FDE", 610.0),
    ("Generic TPU Orange", "TPU", "#F28C28", 305.0),
];
pub const DEMO_JOB_ID: &str = "mock-job";
const TOTAL_LAYERS: u32 = 480;
const TOTAL_MM: f64 = 36_000.0;
const PROGRESS_PER_TICK: f64 = 0.004;
const TICK: Duration = Duration::from_millis(1000);

/// `paused` and `cancel` are set by [`PrinterAdapter::send_command`] and read by the simulation loop.
#[derive(Default)]
pub struct MockAdapter { paused: AtomicBool, cancel: AtomicBool }

fn approach(cur: f64, target: f64, rate: f64) -> f64 { cur + (target - cur) * rate }
fn round1(v: f64) -> f64 { (v * 10.0).round() / 10.0 }

/// Where the simulated tool change is: tick 0 pulls back, ticks 1-2 have no active tray, then the next tray feeds.
struct Change { tick: u8, next: usize }

#[async_trait]
impl PrinterAdapter for MockAdapter {
    fn kind(&self) -> &'static str { "mock" }

    async fn run(&self, machine_id: &str, sink: &EventSink) -> Result<(), AdapterError> {
        let id = machine_id.to_owned();
        sink.emit(CockpitEvent::Connection(ConnectionEvent { machine_id: id.clone(), status: ConnectionStatus::Connected, message: None, ts: now() }));
        let (mut nozzle, mut bed, mut chamber) = (24.0_f64, 24.0_f64, 24.0_f64);
        let (mut progress, mut used_mm) = (0.0_f64, 0.0_f64);
        let mut active: Option<usize> = Some(0);
        let mut change: Option<Change> = None;
        let mut cooldown = 0u8; // idle ticks after a finished job
        let mut finished = false;
        let mut started = false; // the first printing tick only announces the job, with nothing extruded yet

        loop {
            let heating = !finished && (nozzle < 210.0 || bed < 53.0);
            nozzle = approach(nozzle, if finished { 24.0 } else { 215.0 }, 0.4);
            bed = approach(bed, if finished { 24.0 } else { 55.0 }, 0.4);
            chamber = approach(chamber, 38.0, 0.02);

            let mut job_state = None;
            if self.cancel.swap(false, Ordering::SeqCst) && !finished {
                job_state = Some("cancelled");
                finished = true;
                cooldown = 3;
                self.paused.store(false, Ordering::SeqCst);
            } else if finished {
                if cooldown == 0 { finished = false; started = false; progress = 0.0; used_mm = 0.0; active = Some(0); change = None; } else { cooldown -= 1; }
            } else if self.paused.load(Ordering::SeqCst) && started {
                job_state = Some("paused"); // nothing is extruded and nothing advances
            } else if !heating {
                job_state = Some("running");
                if let Some(c) = change.as_mut() {
                    match c.tick {
                        0 => used_mm -= 36.0,                // pull-back while the old tray still feeds
                        1 | 2 => { active = None; used_mm += 7.0; } // ~14 mm load of the next tray, nothing active
                        _ => { active = Some(c.next); change = None; }
                    }
                    if let Some(c) = change.as_mut() { c.tick += 1; }
                } else if !started {
                    started = true;
                } else {
                    progress = (progress + PROGRESS_PER_TICK).min(1.0);
                    used_mm += PROGRESS_PER_TICK * TOTAL_MM;
                    let quarter = ((progress * 4.0) as usize).min(3);
                    if progress >= 1.0 {
                        job_state = Some("completed");
                        finished = true;
                        cooldown = 3;
                    } else if Some(quarter) != active {
                        change = Some(Change { tick: 0, next: quarter });
                    }
                }
            }

            let state = if finished { MachineState::Idle } else if job_state == Some("paused") { MachineState::Paused } else if heating { MachineState::Heating } else { MachineState::Printing };
            let ts = now();
            sink.emit(CockpitEvent::Telemetry(Telemetry {
                machine_id: id.clone(), state,
                nozzle: Temp { current: round1(nozzle), target: if finished { 0.0 } else { 215.0 } },
                bed: Temp { current: round1(bed), target: if finished { 0.0 } else { 55.0 } },
                chamber: Some(Temp { current: round1(chamber), target: 38.0 }), ts: ts.clone(),
            }));
            sink.emit(CockpitEvent::BayState(BayState {
                machine_id: id.clone(), ts: ts.clone(),
                units: vec![BayUnit {
                    unit_index: 0, name: "CFS".into(), humidity_pct: Some(34.0), temp_c: Some(31.0),
                    slots: DEMO_SLOTS.iter().enumerate().map(|(i, s)| BaySlot {
                        slot_index: i as i64,
                        state: if active == Some(i) && matches!(job_state, Some("running" | "paused")) { SlotState::Active } else { SlotState::Loaded },
                        material_class: Some(s.1.into()), name: Some(s.0.into()), color_hex: Some(s.2.into()),
                        remaining_g: None, // like a real printer: remaining weight comes from Stockroom's stock records
                    }).collect(),
                }],
            }));
            if let Some(js) = job_state {
                sink.emit(CockpitEvent::JobProgress(JobProgress {
                    machine_id: id.clone(), job_id: DEMO_JOB_ID.into(), name: "benchy_multicolor.gcode".into(), state: js.into(),
                    progress: (progress * 1000.0).round() / 1000.0,
                    layer: Some((progress * TOTAL_LAYERS as f64) as u32), total_layers: Some(TOTAL_LAYERS),
                    eta_s: Some(((1.0 - progress) / PROGRESS_PER_TICK) as u64),
                    filament_used_mm: Some(used_mm.max(0.0)),
                    active_slot: active.map(|i| (0, i as i64)), ts,
                }));
            }
            tokio::time::sleep(TICK).await;
        }
    }

    async fn send_command(&self, _id: &str, cmd: Command) -> Result<(), AdapterError> {
        match cmd {
            Command::Pause => self.paused.store(true, Ordering::SeqCst),
            Command::Resume => self.paused.store(false, Ordering::SeqCst),
            Command::Cancel => self.cancel.store(true, Ordering::SeqCst),
        }
        Ok(())
    }
}
