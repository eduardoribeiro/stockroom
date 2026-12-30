//! End to end: normalized events -> tracker -> stock deduction, job record and audit trail.
use std::time::Duration;

use serde_json::Value;
use sqlx::SqlitePool;
use stockroom::{
    adapters::*,
    consumption::{self, mm_to_grams},
    db,
    state::AppState,
};

async fn setup() -> (AppState, String, String) {
    let st = AppState { db: db::connect("sqlite::memory:").await.unwrap(), adapters: AdapterManager::new(), require_token: false };
    let t = "2026-01-01T00:00:00Z";
    sqlx::query("INSERT INTO machines (id,tech_type,name,adapter_kind,created_at,updated_at) VALUES ('m1','fdm','K2','moonraker',?,?)").bind(t).bind(t).execute(&st.db).await.unwrap();
    sqlx::query("INSERT INTO materials (id,tech_type,material_class,brand,name,specs,created_at,updated_at) VALUES ('mat','fdm','PLA','eSUN','PLA+','{}',?,?)").bind(t).bind(t).execute(&st.db).await.unwrap();
    for (id, g) in [("spoolA", 1000.0), ("spoolB", 500.0)] {
        sqlx::query("INSERT INTO stock_items (id,material_id,tech_type,variant,unit,initial_qty,remaining_qty,status,created_at,updated_at) VALUES (?, 'mat','fdm','{}','g',?,?,'new',?,?)").bind(id).bind(g).bind(g).bind(t).bind(t).execute(&st.db).await.unwrap();
    }
    (st, "spoolA".into(), "spoolB".into())
}

async fn assign(db: &SqlitePool, slot: i64, stock: &str) {
    sqlx::query("INSERT INTO material_bays (id,machine_id,unit_index,slot_index,stock_item_id,state,updated_at) VALUES (?, 'm1', 0, ?, ?, 'loaded', 'x')").bind(format!("b{slot}")).bind(slot).bind(stock).execute(db).await.unwrap();
}

fn bays(units: &[i64]) -> CockpitEvent {
    CockpitEvent::BayState(BayState {
        machine_id: "m1".into(), ts: now(),
        units: units.iter().map(|u| BayUnit { unit_index: *u, name: "CFS".into(), humidity_pct: None, temp_c: None, slots: vec![] }).collect(),
    })
}
fn idle() -> CockpitEvent {
    CockpitEvent::Telemetry(Telemetry { machine_id: "m1".into(), state: MachineState::Idle, nozzle: Temp::default(), bed: Temp::default(), chamber: None, ts: now() })
}
fn job(state: &str, used: f64, active: Option<(i64, i64)>) -> CockpitEvent {
    CockpitEvent::JobProgress(JobProgress {
        machine_id: "m1".into(), job_id: "m1:a.gcode".into(), name: "a.gcode".into(), state: state.into(), progress: 0.5,
        layer: None, total_layers: None, eta_s: None, filament_used_mm: Some(used), active_slot: active, ts: now(),
    })
}

async fn settle(st: &AppState, expect_state: &str) {
    for _ in 0..100 {
        let s: Option<String> = sqlx::query_scalar("SELECT state FROM jobs WHERE machine_id='m1' ORDER BY created_at DESC LIMIT 1").fetch_optional(&st.db).await.unwrap();
        if s.as_deref() == Some(expect_state) { return; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("job never reached {expect_state}");
}

async fn remaining(db: &SqlitePool, id: &str) -> f64 { sqlx::query_scalar("SELECT remaining_qty FROM stock_items WHERE id = ?").bind(id).fetch_one(db).await.unwrap() }

#[tokio::test]
async fn books_a_two_colour_print_with_tool_change_and_pullback() {
    let (st, a, b) = setup().await;
    assign(&st.db, 0, &a).await;
    assign(&st.db, 1, &b).await;
    consumption::spawn(st.clone());
    tokio::time::sleep(Duration::from_millis(50)).await; // let the service subscribe
    let sink = &st.adapters.sink;
    sink.emit(idle());
    sink.emit(bays(&[0]));
    for ev in [
        job("running", 0.0, Some((0, 0))), job("running", 1000.0, Some((0, 0))), job("running", 964.0, Some((0, 0))), // 36 mm pull-back
        job("running", 978.0, None),                                  // tool change gap
        job("running", 1100.0, Some((0, 1))), job("completed", 1200.0, Some((0, 1))),
    ] { sink.emit(ev); }
    settle(&st, "completed").await;

    let (ra, rb) = (remaining(&st.db, &a).await, remaining(&st.db, &b).await);
    assert!((1000.0 - ra - mm_to_grams(964.0, 1.75, 1.24)).abs() < 1e-6, "spool A used {}", 1000.0 - ra);
    assert!((500.0 - rb - mm_to_grams(236.0, 1.75, 1.24)).abs() < 1e-6, "spool B used {}", 500.0 - rb);
    let (state, consumed, unbooked): (String, String, f64) = sqlx::query_as("SELECT state, consumed, unbooked_mm FROM jobs").fetch_one(&st.db).await.unwrap();
    assert_eq!((state.as_str(), unbooked), ("completed", 0.0));
    let consumed: Vec<Value> = serde_json::from_str(&consumed).unwrap();
    assert_eq!(consumed.len(), 2);
    let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_adjustments WHERE reason='consumption'").fetch_one(&st.db).await.unwrap();
    assert!(audit >= 2);
    let status: String = sqlx::query_scalar("SELECT status FROM stock_items WHERE id='spoolA'").fetch_one(&st.db).await.unwrap();
    assert_eq!(status, "open", "a new spool becomes open once used");
}

#[tokio::test]
async fn unassigned_slot_is_not_guessed_and_the_length_is_recorded() {
    let (st, a, _) = setup().await;
    assign(&st.db, 0, &a).await; // slot 1 has no spool
    consumption::spawn(st.clone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sink = &st.adapters.sink;
    sink.emit(bays(&[0]));
    for ev in [job("running", 0.0, Some((0, 1))), job("running", 400.0, Some((0, 1))), job("completed", 500.0, Some((0, 1)))] { sink.emit(ev); }
    settle(&st, "completed").await; // the print itself completed; it just could not be booked
    assert_eq!(remaining(&st.db, &a).await, 1000.0, "the other spool must not be charged");
    let unbooked: f64 = sqlx::query_scalar("SELECT unbooked_mm FROM jobs").fetch_one(&st.db).await.unwrap();
    assert_eq!(unbooked, 500.0);
}

#[tokio::test]
async fn toolhead_printer_and_spool_never_below_zero() {
    let (st, _, b) = setup().await;
    sqlx::query("INSERT INTO material_bays (id,machine_id,unit_index,slot_index,stock_item_id,state,updated_at) VALUES ('t','m1',254,0,?, 'loaded','x')").bind(&b).execute(&st.db).await.unwrap();
    sqlx::query("UPDATE stock_items SET remaining_qty = 1.0 WHERE id = ?").bind(&b).execute(&st.db).await.unwrap();
    consumption::spawn(st.clone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sink = &st.adapters.sink;
    sink.emit(bays(&[254]));
    for ev in [job("running", 0.0, Some((254, 0))), job("completed", 2000.0, Some((254, 0)))] { sink.emit(ev); }
    settle(&st, "completed").await;
    assert_eq!(remaining(&st.db, &b).await, 0.0);
    let status: String = sqlx::query_scalar("SELECT status FROM stock_items WHERE id = ?").bind(&b).fetch_one(&st.db).await.unwrap();
    assert_eq!(status, "empty");
}

#[tokio::test]
async fn reprinting_a_file_inherits_its_plan() {
    let (st, a, _) = setup().await;
    assign(&st.db, 0, &a).await;
    sqlx::query("INSERT INTO jobs (id,machine_id,tech_type,name,state,planned_materials,created_at) VALUES ('old','m1','fdm','a.gcode','completed','[{\"slot\":[0,0],\"material_class\":\"PLA\",\"required_g\":10}]','2026-01-01')").execute(&st.db).await.unwrap();
    consumption::spawn(st.clone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    st.adapters.sink.emit(bays(&[0]));
    st.adapters.sink.emit(job("running", 0.0, Some((0, 0))));
    settle(&st, "running").await;
    let planned: String = sqlx::query_scalar("SELECT planned_materials FROM jobs WHERE id != 'old'").fetch_one(&st.db).await.unwrap();
    assert!(planned.contains("required_g"));
}

#[tokio::test]
async fn pause_and_resume_are_stored_even_though_progress_does_not_move() {
    let (st, a, _) = setup().await;
    assign(&st.db, 0, &a).await;
    consumption::spawn(st.clone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    st.adapters.sink.emit(idle());
    st.adapters.sink.emit(bays(&[0]));
    st.adapters.sink.emit(job("running", 0.0, Some((0, 0))));
    settle(&st, "running").await;
    st.adapters.sink.emit(job("paused", 10.0, Some((0, 0)))); // same progress (0.5) as before
    settle(&st, "paused").await;
    st.adapters.sink.emit(job("running", 20.0, Some((0, 0))));
    settle(&st, "running").await;
}
