use std::str::FromStr;

use serde_json::json;
use sqlx::{sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions}, SqlitePool};

use crate::{adapters::mock::{DEMO_JOB_ID, DEMO_SLOTS}, state::{new_id, now}};

pub async fn connect(url: &str) -> anyhow::Result<SqlitePool> {
    let opts = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true).foreign_keys(true).journal_mode(SqliteJournalMode::Wal);
    // In-memory databases are per-connection, so keep a single one for them (tests).
    let max = if url.contains(":memory:") { 1 } else { 8 };
    let pool = SqlitePoolOptions::new().max_connections(max).connect_with(opts).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Inserts a demo mock machine with a 4-slot CFS, stock, a job and profiles — only into an empty DB.
pub async fn seed_demo(db: &SqlitePool) -> anyhow::Result<()> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM machines").fetch_one(db).await?;
    if n > 0 { return Ok(()); }
    let t = now();
    let machine = new_id();
    sqlx::query("INSERT INTO machines (id, tech_type, name, adapter_kind, connection, capabilities, registry_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?)")
        .bind(&machine).bind("fdm").bind("K2 Plus (demo)").bind("mock").bind("{}")
        .bind(json!({
            "tech_type": "fdm", "kinematics": "corexy", "enclosure": "full", "heated_chamber": {"active": true, "max_temp_c": 60},
            "build_volume_mm": {"x": 350, "y": 350, "z": 350},
            "multi_material": {"units": [{"type": "cfs", "slots": 4, "max_units": 4}]}
        }).to_string())
        .bind("creality-k2-plus").bind(&t).bind(&t).execute(db).await?;

    let mut planned = vec![];
    let mut pla_id = None;
    for (i, (name, class, hex, remaining)) in DEMO_SLOTS.iter().enumerate() {
        let mat = new_id();
        let (brand, short) = name.split_once(' ').unwrap();
        sqlx::query("INSERT INTO materials (id, tech_type, material_class, brand, name, specs, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?)")
            .bind(&mat).bind("fdm").bind(class).bind(brand).bind(short).bind(json!({"diameter_mm": 1.75}).to_string()).bind(&t).bind(&t).execute(db).await?;
        if i == 0 { pla_id = Some(mat.clone()); }
        let stock = new_id();
        sqlx::query("INSERT INTO stock_items (id, material_id, tech_type, variant, unit, initial_qty, remaining_qty, location, status, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&stock).bind(&mat).bind("fdm").bind(json!({"color_hex": hex}).to_string()).bind("g")
            .bind(1000.0).bind(remaining).bind("CFS").bind("open").bind(&t).bind(&t).execute(db).await?;
        sqlx::query("INSERT INTO material_bays (id, machine_id, unit_index, slot_index, stock_item_id, state, material_snapshot, updated_at) VALUES (?,?,?,?,?,?,?,?)")
            .bind(new_id()).bind(&machine).bind(0).bind(i as i64).bind(&stock).bind("loaded")
            .bind(json!({"material_class": class, "name": name, "color_hex": hex, "remaining": remaining}).to_string()).bind(&t).execute(db).await?;
        // Slot 1 deliberately asks for more than is left, so the material check shows a warning.
        let need = [120.0, 200.0, 80.0, 30.0][i];
        planned.push(json!({"slot": [0, i], "material_class": class, "color_hex": hex, "required_g": need}));
    }
    sqlx::query("INSERT INTO jobs (id, machine_id, tech_type, name, state, progress, planned_materials, started_at, created_at) VALUES (?,?,?,?,?,?,?,?,?)")
        .bind(DEMO_JOB_ID).bind(&machine).bind("fdm").bind("benchy_multicolor.gcode").bind("running").bind(0.0)
        .bind(serde_json::Value::Array(planned).to_string()).bind(&t).bind(&t).execute(db).await?;
    if let Some(pla) = pla_id {
        sqlx::query("INSERT INTO profiles (id, tech_type, name, material_id, machine_id, machine_match, environment, settings, source, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
            .bind(new_id()).bind("fdm").bind("PLA+ on K2 Plus").bind(&pla).bind(&machine).bind(None::<String>).bind("{}")
            .bind(json!({"nozzle_temp_c": 215, "bed_temp_c": 55, "part_fan_pct": 100}).to_string()).bind("registry").bind(&t).bind(&t).execute(db).await?;
        sqlx::query("INSERT INTO profiles (id, tech_type, name, material_id, machine_id, machine_match, environment, settings, source, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
            .bind(new_id()).bind("fdm").bind("PLA+ in enclosed printers").bind(&pla).bind(None::<String>)
            .bind(json!({"tech_type": "fdm", "enclosure": ["full"]}).to_string())
            .bind(json!({"ambient_temp_c": {"min": 28}, "enclosure_closed": true}).to_string())
            .bind(json!({"nozzle_temp_c": 210, "bed_temp_c": 50}).to_string()).bind("registry").bind(&t).bind(&t).execute(db).await?;
    }
    Ok(())
}
