//! Runs the real MoonrakerAdapter against a fake Moonraker WebSocket server.
//! Proves protocol handling; it does NOT prove compatibility with any specific printer firmware.
use std::{sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use stockroom::adapters::{
    moonraker::{MoonrakerAdapter, MoonrakerConfig},
    AdapterManager, CockpitEvent, Command, ConnectionStatus, MachineState, PrinterAdapter, SlotState,
};
use tokio::{net::TcpListener, sync::mpsc};
use tokio_tungstenite::{accept_async, tungstenite::Message};

/// Serves one connection per accept; forwards every RPC method it receives to `seen`.
async fn fake_moonraker(listener: TcpListener, seen: mpsc::UnboundedSender<String>, drop_after_first_update: bool) {
    while let Ok((sock, _)) = listener.accept().await {
        let seen = seen.clone();
        tokio::spawn(async move {
            let mut ws = accept_async(sock).await.unwrap();
            while let Some(Ok(Message::Text(t))) = ws.next().await {
                let req: Value = serde_json::from_str(&t).unwrap();
                let method = req["method"].as_str().unwrap().to_owned();
                let id = req["id"].clone();
                let _ = seen.send(method.clone());
                let result = match method.as_str() {
                    "printer.objects.list" => json!({"objects": ["extruder", "heater_bed", "print_stats", "virtual_sdcard", "temperature_sensor chamber_temp", "box", "filament_rack", "idle_timeout", "filament_switch_sensor runout", "fan"]}),
                    "printer.objects.subscribe" => {
                        // requested objects must be exactly the ones we care about
                        let mut keys: Vec<_> = req["params"]["objects"].as_object().unwrap().keys().cloned().collect();
                        keys.sort();
                        assert_eq!(keys, ["box", "extruder", "filament_rack", "heater_bed", "idle_timeout", "print_stats", "temperature_sensor chamber_temp", "virtual_sdcard"]);
                        json!({"status": {
                            "extruder": {"temperature": 25.0, "target": 0.0}, "heater_bed": {"temperature": 24.0, "target": 0.0},
                            "temperature_sensor chamber_temp": {"temperature": 26.0},
                            "print_stats": {"state": "standby", "filename": ""}, "virtual_sdcard": {"progress": 0.0},
                            "idle_timeout": {"state": "Ready"}, "filament_rack": {"color_value": "-1", "material_type": "-1"},
                            "box": {"T1": {"state": "connect", "filament": "None", "color_value": ["0ff0000", "000ff00", "-1", "-1"], "material_type": ["000001", "000004", "-1", "-1"]}}}})
                    }
                    _ => json!("ok"),
                };
                ws.send(Message::Text(json!({"jsonrpc": "2.0", "result": result, "id": id}).to_string().into())).await.unwrap();
                if method == "printer.objects.subscribe" {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let upd = json!({"jsonrpc": "2.0", "method": "notify_status_update", "params": [{
                        "extruder": {"temperature": 150.0, "target": 215.0},
                        "print_stats": {"state": "printing", "filename": "benchy.gcode", "print_duration": 300.0, "info": {"current_layer": 5, "total_layer": 50}},
                        "virtual_sdcard": {"progress": 0.5},
                        "box": {"T1": {"state": "connect", "filament": "B", "color_value": ["0ff0000", "000ff00", "-1", "-1"], "material_type": ["000001", "000004", "-1", "-1"]}}}, 1234.5]});
                    ws.send(Message::Text(upd.to_string().into())).await.unwrap();
                    if drop_after_first_update { tokio::time::sleep(Duration::from_millis(900)).await; return; }
                }
            }
        });
    }
}

async fn setup(drop_after_first_update: bool) -> (AdapterManager, Arc<MoonrakerAdapter>, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(fake_moonraker(listener, tx, drop_after_first_update));
    let adapter = Arc::new(MoonrakerAdapter::new(MoonrakerConfig { host: "127.0.0.1".into(), port, api_key: Some("secret".into()) }));
    let mgr = AdapterManager::new();
    (mgr, adapter, rx)
}

async fn wait_for<T>(rx: &mut tokio::sync::broadcast::Receiver<CockpitEvent>, mut f: impl FnMut(&CockpitEvent) -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop { if let Ok(ev) = rx.recv().await { if let Some(v) = f(&ev) { return v; } } }
    }).await.expect("timed out waiting for event")
}

#[tokio::test]
async fn discovers_subscribes_emits_and_sends_commands() {
    let (mgr, adapter, mut seen) = setup(false).await;
    let mut rx = mgr.sink.subscribe();
    mgr.start("m1".into(), adapter.clone());

    // connected, and an unmapped filament-related object is reported rather than guessed at
    let msg = wait_for(&mut rx, |e| match e {
        CockpitEvent::Connection(c) if c.status == ConnectionStatus::Connected => Some(c.message.clone()),
        _ => None,
    }).await;
    assert!(msg.unwrap().contains("filament_switch_sensor runout"));

    // initial snapshot: idle, chamber read from the sensor
    let t = wait_for(&mut rx, |e| matches!(e, CockpitEvent::Telemetry(t) if t.state == MachineState::Idle).then(|| e.clone())).await;
    let CockpitEvent::Telemetry(t) = t else { unreachable!() };
    assert_eq!(t.chamber.unwrap().current, 26.0);

    // partial update merged into cache: printing, nozzle changed, bed retained
    let t = wait_for(&mut rx, |e| match e { CockpitEvent::Telemetry(t) if t.state == MachineState::Printing => Some(t.clone()), _ => None }).await;
    assert_eq!((t.nozzle.current, t.nozzle.target, t.bed.current), (150.0, 215.0, 24.0));

    // events of one update arrive as telemetry, bays, job (in that order)
    // CFS trays: tray B becomes the active one via the partial `box` update
    let bays = wait_for(&mut rx, |e| match e {
        CockpitEvent::BayState(b) if b.units.first().is_some_and(|u| u.slots[1].state == SlotState::Active) => Some(b.clone()),
        _ => None,
    }).await;
    assert_eq!((bays.units[0].slots[1].material_class.as_deref(), bays.units[0].slots[0].color_hex.as_deref()), (Some("PETG"), Some("#FF0000")));
    let j = wait_for(&mut rx, |e| match e { CockpitEvent::JobProgress(j) => Some(j.clone()), _ => None }).await;
    assert_eq!((j.name.as_str(), j.progress, j.layer, j.eta_s), ("benchy.gcode", 0.5, Some(5), Some(300)));
    assert_eq!(j.active_slot, Some((0, 1)));

    // late subscribers get the snapshot
    assert!(mgr.sink.snapshot(Some("m1")).iter().any(|e| e.kind() == "job_progress"));

    // commands reach the printer as the right RPC
    adapter.send_command("m1", Command::Pause).await.unwrap();
    let mut got = vec![];
    while let Ok(Some(m)) = tokio::time::timeout(Duration::from_secs(2), seen.recv()).await {
        got.push(m.clone());
        if m == "printer.print.pause" { break; }
    }
    assert!(got.contains(&"printer.print.pause".to_string()), "rpc methods seen: {got:?}");
    for (cmd, rpc) in [(Command::Resume, "printer.print.resume"), (Command::Cancel, "printer.print.cancel")] {
        adapter.send_command("m1", cmd).await.unwrap();
        let mut found = false;
        while let Ok(Some(m)) = tokio::time::timeout(Duration::from_secs(2), seen.recv()).await { if m == rpc { found = true; break; } }
        assert!(found, "{rpc} was never sent");
    }
    mgr.stop("m1");
}

#[tokio::test]
async fn reconnects_after_drop() {
    let (mgr, adapter, _seen) = setup(true).await;
    let mut rx = mgr.sink.subscribe();
    mgr.start("m2".into(), adapter);
    wait_for(&mut rx, |e| matches!(e, CockpitEvent::Connection(c) if c.status == ConnectionStatus::Connected).then_some(())).await;
    wait_for(&mut rx, |e| matches!(e, CockpitEvent::Connection(c) if c.status == ConnectionStatus::Disconnected).then_some(())).await;
    // supervisor backs off 1s then reconnects
    wait_for(&mut rx, |e| matches!(e, CockpitEvent::Connection(c) if c.status == ConnectionStatus::Connected).then_some(())).await;
    mgr.stop("m2");
}

#[tokio::test]
async fn unreachable_host_reports_disconnected_not_panic() {
    let adapter = Arc::new(MoonrakerAdapter::new(MoonrakerConfig { host: "127.0.0.1".into(), port: 1, api_key: None }));
    let mgr = AdapterManager::new();
    let mut rx = mgr.sink.subscribe();
    mgr.start("m3".into(), adapter);
    let msg = wait_for(&mut rx, |e| match e { CockpitEvent::Connection(c) if c.status == ConnectionStatus::Disconnected => Some(c.message.clone()), _ => None }).await;
    assert!(msg.unwrap().contains("connection failed"));
    mgr.stop("m3");
}
