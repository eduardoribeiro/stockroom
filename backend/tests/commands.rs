//! pause / resume / cancel: validation, cooldown, API surface, and the mock printer honouring them.
use std::{sync::Arc, time::Duration};

use axum::{body::Body, http::{Request, StatusCode}};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use stockroom::{adapters::*, build_app, db, state::AppState};
use tower::ServiceExt;

async fn wait_for<T>(rx: &mut tokio::sync::broadcast::Receiver<CockpitEvent>, mut f: impl FnMut(&CockpitEvent) -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(25), async {
        loop { if let Ok(ev) = rx.recv().await { if let Some(v) = f(&ev) { return v; } } }
    }).await.expect("timed out waiting for event")
}

fn job_event(machine: &str, state: &str) -> CockpitEvent {
    CockpitEvent::JobProgress(JobProgress {
        machine_id: machine.into(), job_id: "j".into(), name: "a.gcode".into(), state: state.into(), progress: 0.3, layer: None, total_layers: None,
        eta_s: None, filament_used_mm: Some(10.0), active_slot: None, ts: now(),
    })
}

#[tokio::test]
async fn mock_printer_pauses_resumes_and_cancels() {
    let mgr = AdapterManager::new().with_cooldown(Duration::from_millis(50));
    let mut rx = mgr.sink.subscribe();
    mgr.start("m".into(), Arc::new(mock::MockAdapter::default()));

    // no job yet -> not applicable
    assert!(matches!(mgr.command("m", Command::Pause).await, Err(CommandError::NotApplicable(Command::Pause))));
    let progress = wait_for(&mut rx, |e| match e { CockpitEvent::JobProgress(j) if j.state == "running" && j.progress > 0.0 => Some(j.progress), _ => None }).await;

    mgr.command("m", Command::Pause).await.unwrap();
    let paused_at = wait_for(&mut rx, |e| match e { CockpitEvent::JobProgress(j) if j.state == "paused" => Some(j.progress), _ => None }).await;
    assert!(paused_at >= progress);
    // resuming a running job / pausing a paused one is rejected
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(matches!(mgr.command("m", Command::Pause).await, Err(CommandError::NotApplicable(_))));
    // while paused, progress does not advance
    let still = wait_for(&mut rx, |e| match e { CockpitEvent::JobProgress(j) => Some((j.state.clone(), j.progress)), _ => None }).await;
    assert_eq!(still, ("paused".into(), paused_at));

    mgr.command("m", Command::Resume).await.unwrap();
    wait_for(&mut rx, |e| matches!(e, CockpitEvent::JobProgress(j) if j.state == "running").then_some(())).await;

    tokio::time::sleep(Duration::from_millis(80)).await;
    mgr.command("m", Command::Cancel).await.unwrap();
    wait_for(&mut rx, |e| matches!(e, CockpitEvent::JobProgress(j) if j.state == "cancelled").then_some(())).await;
    mgr.stop("m");
    assert!(matches!(mgr.command("m", Command::Pause).await, Err(CommandError::NoAdapter)));
}

#[tokio::test]
async fn cooldown_blocks_a_second_command() {
    let mgr = AdapterManager::new().with_cooldown(Duration::from_secs(60));
    mgr.start("m".into(), Arc::new(mock::MockAdapter::default()));
    mgr.sink.emit(job_event("m", "running"));
    mgr.command("m", Command::Pause).await.unwrap();
    mgr.sink.emit(job_event("m", "paused"));
    assert!(matches!(mgr.command("m", Command::Resume).await, Err(CommandError::TooSoon(_))));
    mgr.stop("m");
}

#[tokio::test]
async fn api_status_codes() {
    let st = AppState { db: db::connect("sqlite::memory:").await.unwrap(), adapters: AdapterManager::new(), require_token: false };
    let app = build_app(st.clone());
    let post = |uri: String, body: Value| {
        let app = app.clone();
        async move {
            let res = app.oneshot(Request::post(uri).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let s = res.status();
            (s, serde_json::from_slice::<Value>(&res.into_body().collect().await.unwrap().to_bytes()).unwrap_or(Value::Null))
        }
    };
    let (_, m) = post("/api/v1/machines".into(), json!({"name":"K2","adapter_kind":"mock"})).await;
    let id = m["id"].as_str().unwrap().to_owned();

    assert_eq!(post("/api/v1/machines/nope/commands".into(), json!({"action":"pause"})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(post(format!("/api/v1/machines/{id}/commands"), json!({"action":"explode"})).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, body) = post(format!("/api/v1/machines/{id}/commands"), json!({"action":"pause"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "no job running: {body}");

    st.adapters.sink.emit(job_event(&id, "running"));
    let (s, body) = post(format!("/api/v1/machines/{id}/commands"), json!({"action":"pause"})).await;
    assert_eq!((s, body["accepted"].clone(), body["action"].clone()), (StatusCode::ACCEPTED, json!(true), json!("pause")));
    st.adapters.sink.emit(job_event(&id, "paused"));
    let (s, body) = post(format!("/api/v1/machines/{id}/commands"), json!({"action":"resume"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "second command within the cooldown: {body}");
    assert!(body["error"].as_str().unwrap().contains("wait"));
}

#[test]
fn commands_only_apply_to_the_right_job_states() {
    for done in ["completed", "cancelled", "failed", "queued", ""] {
        for c in [Command::Pause, Command::Resume, Command::Cancel] { assert!(!c.allowed_in(done), "{c:?} must not apply to {done:?}"); }
    }
    assert!(Command::Pause.allowed_in("running") && !Command::Pause.allowed_in("paused"));
    assert!(Command::Resume.allowed_in("paused") && !Command::Resume.allowed_in("running"));
    assert!(Command::Cancel.allowed_in("running") && Command::Cancel.allowed_in("paused"));
}
