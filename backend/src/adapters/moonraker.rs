//! Moonraker (Klipper) adapter.
//!
//! Connects to `ws://{host}:{port}/websocket`, discovers printer objects via
//! `printer.objects.list`, subscribes to the heaters / `print_stats` / `virtual_sdcard`
//! (plus any chamber heater or sensor), and publishes normalized [`CockpitEvent`]s.
//!
//! Creality CFS: the printer's `box` object (units `T1`..`T4`, each with `state`, `color_value[]`,
//! `material_type[]`, the active tray letter in `filament`, `dry_and_humidity`, `temperature`) and
//! `filament_rack` (external spool) are mapped to [`BayState`]. The shapes come from the
//! `filaman-creality-cfs` driver, which was verified on a K1, K2 and SparkX i7. Remaining weight is
//! not reported by the printer; Stockroom's own stock records are the source for that.
//! Other multi-material objects (e.g. AMS-like) are only listed in the `Connection` message.
use std::{collections::HashMap, time::Duration};

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::{
    sync::{mpsc, Mutex},
    time::{interval, timeout, Instant, MissedTickBehavior},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

use super::*;

#[derive(Clone, Debug)]
pub struct MoonrakerConfig { pub host: String, pub port: u16, pub api_key: Option<String> }

const KEEPALIVE: Duration = Duration::from_secs(15);
const STALE_AFTER: Duration = Duration::from_secs(45);
const EMIT_EVERY: Duration = Duration::from_millis(500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub struct MoonrakerAdapter {
    pub config: MoonrakerConfig,
    cmd_tx: mpsc::Sender<Command>,
    cmd_rx: Mutex<mpsc::Receiver<Command>>,
}

impl MoonrakerAdapter {
    pub fn new(config: MoonrakerConfig) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(8);
        Self { config, cmd_tx, cmd_rx: Mutex::new(cmd_rx) }
    }
}

// ---------------- pure helpers (unit-tested) ----------------

/// Klipper sends partial updates: merge them one level deep into the cached status.
pub fn merge_status(cache: &mut Value, update: &Value) {
    let (Some(c), Some(u)) = (cache.as_object_mut(), update.as_object()) else { return };
    for (obj, fields) in u {
        match (c.get_mut(obj).and_then(Value::as_object_mut), fields.as_object()) {
            (Some(dst), Some(src)) => dst.extend(src.iter().map(|(k, v)| (k.clone(), v.clone()))),
            _ => { c.insert(obj.clone(), fields.clone()); }
        }
    }
}

/// Objects to subscribe to, given the names the printer reports.
pub fn subscription(objects: &[String]) -> (Value, Option<String>) {
    let wanted = ["extruder", "heater_bed", "print_stats", "virtual_sdcard", "idle_timeout", "box", "filament_rack"];
    let mut sub = serde_json::Map::new();
    for name in objects.iter().filter(|o| wanted.contains(&o.as_str())) { sub.insert(name.clone(), Value::Null); }
    let chamber = objects.iter().find(|o| {
        let l = o.to_lowercase();
        l.contains("chamber") && ["heater_generic ", "temperature_sensor ", "temperature_fan "].iter().any(|p| l.starts_with(p))
    }).cloned();
    if let Some(c) = &chamber { sub.insert(c.clone(), Value::Null); }
    (Value::Object(sub), chamber)
}

/// Objects that look related to multi-material systems but are not mapped; diagnostics only.
pub fn filament_related(objects: &[String]) -> Vec<String> {
    objects.iter().filter(|o| {
        if matches!(o.as_str(), "box" | "filament_rack") { return false; }
        let l = o.to_lowercase();
        ["cfs", "ams", "mmu", "filament", "box", "toolchanger"].iter().any(|k| l.contains(k))
    }).cloned().collect()
}

fn temp(status: &Value, key: &str) -> Option<Temp> {
    let o = status.get(key)?;
    Some(Temp { current: o.get("temperature")?.as_f64()?, target: o.get("target").and_then(Value::as_f64).unwrap_or(0.0) })
}

pub fn telemetry(machine_id: &str, status: &Value, chamber_key: Option<&str>) -> Telemetry {
    let nozzle = temp(status, "extruder").unwrap_or_default();
    let bed = temp(status, "heater_bed").unwrap_or_default();
    let chamber = chamber_key.and_then(|k| temp(status, k));
    let heating = [Some(nozzle), Some(bed), chamber].into_iter().flatten().any(|t| t.target > 0.0 && t.current < t.target - 3.0);
    // Creality printers keep print_stats at "standby" for minutes while they heat, level and purge
    // (~12 min on a SparkX i7), but Klipper's idle_timeout already reads "Printing".
    let preparing = status.pointer("/idle_timeout/state").and_then(Value::as_str) == Some("Printing");
    let state = match status.pointer("/print_stats/state").and_then(Value::as_str) {
        Some("printing") => MachineState::Printing,
        Some("paused") => MachineState::Paused,
        Some("error") => MachineState::Error,
        _ if heating || preparing => MachineState::Heating,
        _ => MachineState::Idle,
    };
    Telemetry { machine_id: machine_id.to_owned(), state, nozzle, bed, chamber, ts: now() }
}

/// Progress of the current/last print. `None` when no file is selected (idle printer).
/// Final states (`completed` / `cancelled` / `failed`) are reported too, so consumers can close the job.
/// `toolhead_mode`: printer without a CFS; the only feeder is the synthetic toolhead bay.
pub fn job_progress(machine_id: &str, status: &Value, toolhead_mode: bool) -> Option<JobProgress> {
    let ps = status.get("print_stats")?;
    let raw = ps.get("state")?.as_str()?;
    let file = ps.get("filename").and_then(Value::as_str).filter(|f| !f.is_empty())?;
    let state = match raw { "printing" => "running", "paused" => "paused", "complete" => "completed", "cancelled" => "cancelled", "error" => "failed", _ => return None };
    let progress = status.pointer("/virtual_sdcard/progress").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
    let duration = ps.get("print_duration").and_then(Value::as_f64).unwrap_or(0.0);
    let eta_s = (matches!(state, "running" | "paused") && progress > 0.01 && duration > 0.0).then(|| (duration * (1.0 - progress) / progress) as u64);
    let layer = |k| ps.pointer(&format!("/info/{k}")).and_then(Value::as_u64).map(|v| v as u32);
    Some(JobProgress {
        machine_id: machine_id.to_owned(), job_id: format!("{machine_id}:{file}"), name: file.to_owned(), state: state.into(),
        progress: if state == "completed" { 1.0 } else { progress },
        layer: layer("current_layer"), total_layers: layer("total_layer"), eta_s,
        filament_used_mm: ps.get("filament_used").and_then(Value::as_f64),
        active_slot: if toolhead_mode { Some((TOOLHEAD_UNIT, 0)) } else { active_tray(status) },
        ts: now(),
    })
}

/// Printers without a CFS still have one feeder: expose it as a bay so a spool can be assigned to it.
pub fn toolhead_bay_state(machine_id: &str, status: &Value) -> BayState {
    let printing = status.pointer("/print_stats/state").and_then(Value::as_str) == Some("printing");
    BayState {
        machine_id: machine_id.to_owned(), ts: now(),
        units: vec![BayUnit {
            unit_index: TOOLHEAD_UNIT, name: "Toolhead".into(), humidity_pct: None, temp_c: None,
            slots: vec![BaySlot {
                slot_index: 0, state: if printing { SlotState::Active } else { SlotState::Loaded },
                material_class: None, name: None, color_hex: None, remaining_g: None,
            }],
        }],
    }
}

// ---------------- Creality CFS mapping ----------------

/// Creality material codes -> (display name, material class used for matching stock).
fn creality_material(raw: &Value) -> Option<(String, String)> {
    let code = match raw { Value::String(s) => s.trim().to_owned(), Value::Number(n) => n.to_string(), _ => return None };
    if code.is_empty() || matches!(code.as_str(), "-1" | "None" | "none") { return None; }
    let name = match code.as_str() {
        "000001" => "PLA", "000002" => "PLA+", "000003" => "ABS", "000004" => "PETG", "000005" => "TPU",
        "000006" => "ASA", "000007" => "PA-CF", "000008" => "PLA-CF", "000009" => "PETG-CF",
        other => other,
    };
    // "PLA+" is a PLA for matching purposes, as in the openmakerdb registry.
    let class = if name == "PLA+" { "PLA" } else { name };
    Some((name.to_owned(), class.to_owned()))
}

/// Creality colours are 7 chars like `0ff0000` (leading zero + RGB hex).
fn creality_color(raw: &Value) -> Option<String> {
    let s = raw.as_str()?.trim().trim_start_matches('#');
    let s = if s.len() == 7 && s.starts_with('0') { &s[1..] } else { s };
    (s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("#{}", s.to_uppercase()))
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? { Value::Number(n) => n.as_f64(), Value::String(s) => s.trim().parse().ok(), _ => None }
}

/// "CFS-lite" -> "CFS Lite"; no type reported (K1/K2) -> "CFS".
pub fn cfs_model_name(raw: Option<&Value>) -> String {
    let text = raw.and_then(Value::as_str).unwrap_or("").trim();
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == '-' || c == '_').filter(|w| !w.is_empty()).collect();
    let cap = |w: &str| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default() };
    match words.as_slice() {
        [] => "CFS".into(),
        [first, rest @ ..] if first.eq_ignore_ascii_case("cfs") => {
            if rest.len() == 1 && rest[0].len() == 1 { return format!("CFS-{}", rest[0].to_uppercase()); }
            std::iter::once("CFS".to_owned()).chain(rest.iter().map(|w| cap(w))).collect::<Vec<_>>().join(" ")
        }
        words => words.iter().map(|w| cap(w)).collect::<Vec<_>>().join(" "),
    }
}

/// The tray currently feeding the toolhead, as (unit_index, slot_index). During a tool change every
/// tray reads `None` for ~20 s, so this is `None` then (never guess).
pub fn active_tray(status: &Value) -> Option<(i64, i64)> {
    let box_ = status.get("box")?;
    (0..4).find_map(|u| {
        let unit = box_.get(format!("T{}", u + 1))?;
        if unit.get("state")?.as_str()? != "connect" { return None; }
        let fil = unit.get("filament")?.as_str()?.trim().to_uppercase();
        let letter = fil.chars().last()?;
        (!matches!(fil.as_str(), "NONE" | "-1" | "0" | "")).then_some(())?;
        Some((u, "ABCD".find(letter)? as i64))
    })
}

/// `None` when the printer reports no `box` object (e.g. a K1 without CFS): no bays to show.
pub fn bay_state(machine_id: &str, status: &Value) -> Option<BayState> {
    let box_ = status.get("box")?;
    let active = active_tray(status);
    let mut units = vec![];
    for u in 0..4i64 {
        let Some(unit) = box_.get(format!("T{}", u + 1)).filter(|x| x.get("state").and_then(Value::as_str) == Some("connect")) else { continue };
        let colors = unit.get("color_value").and_then(Value::as_array);
        let mats = unit.get("material_type").and_then(Value::as_array);
        let slots = (0..4usize).map(|i| {
            let color_hex = colors.and_then(|c| c.get(i)).and_then(creality_color);
            let mat = mats.and_then(|m| m.get(i)).and_then(creality_material);
            let is_active = active == Some((u, i as i64));
            BaySlot {
                slot_index: i as i64,
                state: if is_active { SlotState::Active } else if color_hex.is_some() || mat.is_some() { SlotState::Loaded } else { SlotState::Empty },
                material_class: mat.as_ref().map(|m| m.1.clone()),
                name: mat.map(|m| m.0),
                color_hex,
                remaining_g: None, // not reported by the printer
            }
        }).collect();
        units.push(BayUnit {
            unit_index: u, name: cfs_model_name(box_.get("type")),
            humidity_pct: number(unit.get("dry_and_humidity")), temp_c: number(unit.get("temperature")), slots,
        });
    }
    // External spool: only when the printer has a material or colour set for it.
    if let Some(rack) = status.get("filament_rack") {
        let color_hex = rack.get("color_value").and_then(creality_color);
        let mat = rack.get("material_type").and_then(creality_material);
        if color_hex.is_some() || mat.is_some() {
            units.push(BayUnit {
                unit_index: EXTERNAL_UNIT, name: "External".into(), humidity_pct: None, temp_c: None,
                slots: vec![BaySlot {
                    slot_index: 0, state: SlotState::Loaded, material_class: mat.as_ref().map(|m| m.1.clone()),
                    name: mat.map(|m| m.0), color_hex, remaining_g: None,
                }],
            });
        }
    }
    Some(BayState { machine_id: machine_id.to_owned(), units, ts: now() })
}

fn rpc(id: u64, method: &str, params: Value) -> Message {
    Message::Text(json!({ "jsonrpc": "2.0", "method": method, "params": params, "id": id }).to_string().into())
}

fn rpc_method(cmd: Command) -> &'static str {
    match cmd { Command::Pause => "printer.print.pause", Command::Resume => "printer.print.resume", Command::Cancel => "printer.print.cancel" }
}

#[derive(Clone, Copy)]
enum Pending { List, Subscribe, Other }

fn emit_state(sink: &EventSink, id: &str, status: &Value, chamber: Option<&str>, toolhead_mode: bool) {
    sink.emit(CockpitEvent::Telemetry(telemetry(id, status, chamber)));
    let bays = if toolhead_mode { Some(toolhead_bay_state(id, status)) } else { bay_state(id, status) };
    if let Some(b) = bays { sink.emit(CockpitEvent::BayState(b)); }
    if let Some(j) = job_progress(id, status, toolhead_mode) { sink.emit(CockpitEvent::JobProgress(j)); }
}

fn err(msg: impl Into<String>) -> AdapterError { AdapterError::Connection(msg.into()) }

#[async_trait]
impl PrinterAdapter for MoonrakerAdapter {
    fn kind(&self) -> &'static str { "moonraker" }

    async fn run(&self, machine_id: &str, sink: &EventSink) -> Result<(), AdapterError> {
        let url = format!("ws://{}:{}/websocket", self.config.host, self.config.port);
        let mut req = url.as_str().into_client_request().map_err(|e| err(format!("bad url {url}: {e}")))?;
        if let Some(k) = &self.config.api_key {
            req.headers_mut().insert("X-Api-Key", k.parse().map_err(|_| err("api_key contains invalid characters"))?);
        }
        let (ws, _) = timeout(CONNECT_TIMEOUT, connect_async(req)).await
            .map_err(|_| err(format!("timed out connecting to {url}")))?
            .map_err(|e| err(format!("{url}: {e}")))?;
        let (mut tx, mut rx) = ws.split();

        let mut cmds = self.cmd_rx.lock().await;
        while cmds.try_recv().is_ok() {} // drop commands queued while disconnected: never replay a stale cancel

        let mut next_id = 1u64;
        let mut pending: HashMap<u64, Pending> = HashMap::new();
        let send = |tx_msg: Message, kind: Pending, id: &mut u64, pending: &mut HashMap<u64, Pending>| {
            pending.insert(*id, kind);
            *id += 1;
            tx_msg
        };
        let m = send(rpc(next_id, "printer.objects.list", json!({})), Pending::List, &mut next_id, &mut pending);
        tx.send(m).await.map_err(|e| err(e.to_string()))?;

        let mut status = json!({});
        let mut chamber: Option<String> = None;
        // No `box` object at all => a printer without a CFS (e.g. K1). A CFS printer whose box is
        // briefly unplugged still lists `box`, so it never falls back to the toolhead (nothing is booked then).
        let mut toolhead_mode = false;
        let mut dirty = false;
        let mut last_rx = Instant::now();
        let mut keepalive = interval(KEEPALIVE);
        let mut emit = interval(EMIT_EVERY);
        emit.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                frame = rx.next() => {
                    let msg = frame.ok_or_else(|| err("connection closed"))?.map_err(|e| err(e.to_string()))?;
                    last_rx = Instant::now();
                    let Message::Text(text) = msg else {
                        if matches!(msg, Message::Close(_)) { return Err(err("closed by printer")); }
                        continue;
                    };
                    let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };

                    if let Some(id) = v.get("id").and_then(Value::as_u64) {
                        let kind = pending.remove(&id).unwrap_or(Pending::Other);
                        if let Some(e) = v.get("error") {
                            let m = e.get("message").and_then(Value::as_str).unwrap_or("rpc error");
                            match kind {
                                Pending::Other => tracing::warn!(machine = machine_id, "moonraker rpc error: {m}"),
                                _ => return Err(err(format!("moonraker: {m}"))),
                            }
                            continue;
                        }
                        match kind {
                            Pending::List => {
                                let names: Vec<String> = v.pointer("/result/objects").and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                                let (sub, ch) = subscription(&names);
                                chamber = ch;
                                toolhead_mode = !names.iter().any(|n| n == "box");
                                let related = filament_related(&names);
                                if !related.is_empty() {
                                    tracing::info!(machine = machine_id, "filament-related printer objects: {related:?}");
                                }
                                sink.emit(CockpitEvent::Connection(ConnectionEvent {
                                    machine_id: machine_id.to_owned(), status: ConnectionStatus::Connected, ts: now(),
                                    message: (!related.is_empty()).then(|| format!("filament-related objects (not yet mapped): {}", related.join(", "))),
                                }));
                                let m = send(rpc(next_id, "printer.objects.subscribe", json!({ "objects": sub })), Pending::Subscribe, &mut next_id, &mut pending);
                                tx.send(m).await.map_err(|e| err(e.to_string()))?;
                            }
                            Pending::Subscribe => {
                                if let Some(s) = v.pointer("/result/status") { merge_status(&mut status, s); }
                                emit_state(sink, machine_id, &status, chamber.as_deref(), toolhead_mode);
                            }
                            Pending::Other => {}
                        }
                    } else {
                        match v.get("method").and_then(Value::as_str) {
                            Some("notify_status_update") => {
                                if let Some(u) = v.pointer("/params/0") { merge_status(&mut status, u); dirty = true; }
                            }
                            Some("notify_klippy_disconnected") | Some("notify_klippy_shutdown") => {
                                return Err(err("Klipper is not ready (disconnected/shutdown)"));
                            }
                            _ => {}
                        }
                    }
                }
                _ = emit.tick() => {
                    if dirty { dirty = false; emit_state(sink, machine_id, &status, chamber.as_deref(), toolhead_mode); }
                }
                Some(cmd) = cmds.recv() => {
                    tracing::info!(machine = machine_id, ?cmd, "sending print command");
                    let m = send(rpc(next_id, rpc_method(cmd), json!({})), Pending::Other, &mut next_id, &mut pending);
                    tx.send(m).await.map_err(|e| err(e.to_string()))?;
                }
                _ = keepalive.tick() => {
                    if last_rx.elapsed() > STALE_AFTER { return Err(err("no data from printer for 45s")); }
                    let m = send(rpc(next_id, "server.info", json!({})), Pending::Other, &mut next_id, &mut pending);
                    tx.send(m).await.map_err(|e| err(e.to_string()))?;
                }
            }
        }
    }

    async fn send_command(&self, _machine_id: &str, cmd: Command) -> Result<(), AdapterError> {
        self.cmd_tx.try_send(cmd).map_err(|_| err("command queue full or adapter stopped"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_is_one_level_deep() {
        let mut c = json!({"extruder": {"temperature": 20.0, "target": 0.0}});
        merge_status(&mut c, &json!({"extruder": {"temperature": 30.0}, "heater_bed": {"target": 60.0}}));
        assert_eq!(c, json!({"extruder": {"temperature": 30.0, "target": 0.0}, "heater_bed": {"target": 60.0}}));
    }

    #[test]
    fn subscription_picks_known_objects_and_chamber() {
        let names: Vec<String> = ["extruder", "heater_bed", "fan", "print_stats", "virtual_sdcard", "temperature_sensor chamber_temp", "heater_generic Chamber", "temperature_sensor mcu"]
            .iter().map(|s| s.to_string()).collect();
        let (sub, ch) = subscription(&names);
        assert_eq!(ch.as_deref(), Some("temperature_sensor chamber_temp"));
        assert!(sub.get("print_stats").is_some() && sub.get("fan").is_none() && sub.get("temperature_sensor mcu").is_none());
    }

    #[test]
    fn unmapped_filament_objects_reported_but_not_mapped_ones() {
        let names: Vec<String> = ["extruder", "box", "filament_rack", "filament_switch_sensor runout", "gcode_macro M1"].iter().map(|s| s.to_string()).collect();
        assert_eq!(filament_related(&names), ["filament_switch_sensor runout"]);
        assert!(subscription(&names).0.get("box").is_some() && subscription(&names).0.get("filament_rack").is_some());
    }

    fn k2_status() -> Value {
        json!({
            "box": {"type": "", "T1": {"state": "connect", "filament": "B", "color_value": ["0ff0000", "000ff00", "-1", "-1"],
                       "material_type": ["000001", "000002", "-1", "-1"], "dry_and_humidity": 31, "temperature": "28"},
                    "T2": {"state": "disconnect"}},
            "filament_rack": {"color_value": "-1", "material_type": "-1"},
        })
    }

    #[test]
    fn maps_cfs_trays() {
        let b = bay_state("m", &k2_status()).unwrap();
        assert_eq!(b.units.len(), 1, "disconnected T2 and empty external spool are omitted");
        let u = &b.units[0];
        assert_eq!((u.unit_index, u.name.as_str(), u.humidity_pct, u.temp_c), (0, "CFS", Some(31.0), Some(28.0)));
        let s = &u.slots;
        assert_eq!((s[0].color_hex.as_deref(), s[0].material_class.as_deref(), s[0].state), (Some("#FF0000"), Some("PLA"), SlotState::Loaded));
        // PLA+ is shown as PLA+ but matches as PLA; tray B is the active one
        assert_eq!((s[1].name.as_deref(), s[1].material_class.as_deref(), s[1].state), (Some("PLA+"), Some("PLA"), SlotState::Active));
        assert_eq!(s[2].state, SlotState::Empty);
        assert!(s.iter().all(|x| x.remaining_g.is_none()));
        assert_eq!(active_tray(&k2_status()), Some((0, 1)));
    }

    #[test]
    fn tool_change_gap_has_no_active_tray() {
        let mut st = k2_status();
        st["box"]["T1"]["filament"] = Value::Null; // all trays read None between two colours
        assert_eq!(active_tray(&st), None);
        assert!(bay_state("m", &st).unwrap().units[0].slots.iter().all(|s| s.state != SlotState::Active));
    }

    #[test]
    fn cfs_lite_two_units_and_external_spool() {
        let st = json!({
            "box": {"type": "CFS-lite",
                    "T1": {"state": "connect", "filament": "None", "color_value": ["0ffffff"], "material_type": ["000004"]},
                    "T2": {"state": "connect", "filament": "D", "color_value": [], "material_type": []}},
            "filament_rack": {"color_value": "00000ff", "material_type": "000005"},
        });
        let b = bay_state("m", &st).unwrap();
        assert_eq!(b.units.iter().map(|u| (u.unit_index, u.name.as_str())).collect::<Vec<_>>(), [(0, "CFS Lite"), (1, "CFS Lite"), (255, "External")]);
        assert_eq!(b.units[1].slots[3].state, SlotState::Active, "the tray the printer reports as feeding is active even without colour/material data");
        assert_eq!(b.units[1].slots[0].state, SlotState::Empty);
        assert_eq!((b.units[2].slots[0].material_class.as_deref(), b.units[2].slots[0].color_hex.as_deref()), (Some("TPU"), Some("#0000FF")));
    }

    #[test]
    fn no_box_means_no_bays() {
        assert!(bay_state("m", &json!({"extruder": {}})).is_none()); // K1 without CFS
    }

    #[test]
    fn model_names() {
        assert_eq!(cfs_model_name(None), "CFS");
        assert_eq!(cfs_model_name(Some(&json!("CFS-lite"))), "CFS Lite");
        assert_eq!(cfs_model_name(Some(&json!("CFS-C"))), "CFS-C");
        assert_eq!(cfs_model_name(Some(&json!("smart-box"))), "Smart Box");
    }

    #[test]
    fn preparing_counts_as_heating() {
        let st = json!({"print_stats": {"state": "standby"}, "idle_timeout": {"state": "Printing"}, "extruder": {"temperature": 210.0, "target": 210.0}});
        assert_eq!(telemetry("m", &st, None).state, MachineState::Heating);
        assert_eq!(telemetry("m", &json!({"print_stats": {"state": "standby"}, "idle_timeout": {"state": "Ready"}}), None).state, MachineState::Idle);
    }

    #[test]
    fn telemetry_states() {
        let heating = json!({"extruder": {"temperature": 100.0, "target": 210.0}, "print_stats": {"state": "standby"}});
        assert_eq!(telemetry("m", &heating, None).state, MachineState::Heating);
        let idle = json!({"extruder": {"temperature": 25.0, "target": 0.0}, "print_stats": {"state": "standby"}});
        assert_eq!(telemetry("m", &idle, None).state, MachineState::Idle);
        let printing = json!({"extruder": {"temperature": 100.0, "target": 210.0}, "print_stats": {"state": "printing"}});
        assert_eq!(telemetry("m", &printing, None).state, MachineState::Printing);
        let ch = json!({"temperature_sensor c": {"temperature": 35.5}});
        assert_eq!(telemetry("m", &ch, Some("temperature_sensor c")).chamber.unwrap().current, 35.5);
    }

    #[test]
    fn job_progress_only_while_active() {
        let s = json!({"print_stats": {"state": "printing", "filename": "a.gcode", "print_duration": 600.0, "info": {"current_layer": 10, "total_layer": 100}}, "virtual_sdcard": {"progress": 0.25}});
        let j = job_progress("m", &s, false).unwrap();
        assert_eq!((j.progress, j.layer, j.total_layers, j.eta_s), (0.25, Some(10), Some(100), Some(1800)));
        // final states are reported (so the job can be closed) with the final filament counter
        let done = json!({"print_stats": {"state": "complete", "filename": "a.gcode", "filament_used": 5000.0}, "virtual_sdcard": {"progress": 1.0}});
        let d = job_progress("m", &done, false).unwrap();
        assert_eq!((d.state.as_str(), d.progress, d.filament_used_mm, d.eta_s), ("completed", 1.0, Some(5000.0), None));
        let cancelled = json!({"print_stats": {"state": "cancelled", "filename": "a.gcode"}});
        assert_eq!(job_progress("m", &cancelled, false).unwrap().state, "cancelled");
        assert!(job_progress("m", &json!({"print_stats": {"state": "standby", "filename": ""}}), false).is_none());
        assert!(job_progress("m", &json!({"print_stats": {"state": "standby", "filename": "a.gcode"}}), false).is_none());
        // printers without a CFS feed from the synthetic toolhead bay
        assert_eq!(job_progress("m", &s, true).unwrap().active_slot, Some((TOOLHEAD_UNIT, 0)));
        let tb = toolhead_bay_state("m", &s);
        assert_eq!((tb.units[0].unit_index, tb.units[0].slots[0].state), (TOOLHEAD_UNIT, SlotState::Active));
    }
}
