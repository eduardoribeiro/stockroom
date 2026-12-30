use axum::{
    extract::{Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use utoipa::{IntoParams, ToSchema};

use crate::{
    adapters::{Command, CommandError},
    domain::{self, BayContents, MachineCaps, MaterialCheckLine, PlannedMaterial},
    error::{AppError, AppResult},
    models::*,
    state::{new_id, now, AppState},
};

pub fn router(state: AppState) -> Router<AppState> {
    let protected = Router::new()
        .route("/materials", get(list_materials).post(create_material))
        .route("/materials/{id}", get(get_material).delete(delete_material))
        .route("/stock-items", get(list_stock).post(create_stock))
        .route("/stock-items/{id}", get(get_stock).patch(update_stock).delete(delete_stock))
        .route("/machines", get(list_machines).post(create_machine))
        .route("/machines/{id}", get(get_machine).delete(delete_machine))
        .route("/machines/{id}/commands", post(send_command))
        .route("/machines/{id}/bays", get(list_bays))
        .route("/machines/{id}/bays/{unit}/{slot}", put(assign_bay))
        .route("/jobs", get(list_jobs).post(create_job))
        .route("/jobs/{id}", get(get_job))
        .route("/jobs/{id}/material-check", get(material_check))
        .route("/profiles", get(list_profiles).post(create_profile))
        .route("/profiles/match", get(match_profiles))
        .route("/profiles/{id}", delete(delete_profile))
        .route("/tokens", get(list_tokens).post(create_token))
        .route("/tokens/{id}", delete(delete_token))
        .merge(crate::registry::router())
        .merge(crate::slicer_profiles::router())
        .layer(middleware::from_fn_with_state(state, auth));
    Router::new().route("/health", get(health)).merge(protected)
}

async fn auth(State(st): State<AppState>, req: Request, next: Next) -> Result<Response, AppError> {
    if !st.require_token { return Ok(next.run(req).await); }
    let tok = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ")).ok_or(AppError::Unauthorized)?;
    let hash = hash_token(tok);
    let n = sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE token_hash = ?")
        .bind(now()).bind(hash).execute(&st.db).await?.rows_affected();
    if n == 0 { return Err(AppError::Unauthorized); }
    Ok(next.run(req).await)
}

fn hash_token(t: &str) -> String { hex::encode(Sha256::digest(t.as_bytes())) }

// ---------------- health ----------------
#[derive(Serialize, ToSchema)]
pub struct Health { pub status: &'static str, pub version: &'static str }

#[utoipa::path(get, path = "/api/v1/health", tag = "system", responses((status = 200, body = Health)))]
pub async fn health() -> Json<Health> { Json(Health { status: "ok", version: env!("CARGO_PKG_VERSION") }) }

// ---------------- materials ----------------
#[utoipa::path(get, path = "/api/v1/materials", tag = "inventory", responses((status = 200, body = Vec<Material>)))]
pub async fn list_materials(State(st): State<AppState>) -> AppResult<Json<Vec<Material>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM materials ORDER BY brand, name").fetch_all(&st.db).await?))
}

#[utoipa::path(post, path = "/api/v1/materials", tag = "inventory", request_body = NewMaterial, responses((status = 201, body = Material)))]
pub async fn create_material(State(st): State<AppState>, Json(b): Json<NewMaterial>) -> AppResult<(StatusCode, Json<Material>)> {
    let id = new_id();
    let t = now();
    sqlx::query("INSERT INTO materials (id, tech_type, material_class, brand, name, specs, registry_id, provenance, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&b.tech_type).bind(&b.material_class).bind(&b.brand).bind(&b.name)
        .bind(b.specs.to_string()).bind(&b.registry_id).bind(b.provenance.as_ref().map(Value::to_string)).bind(&t).bind(&t)
        .execute(&st.db).await?;
    Ok((StatusCode::CREATED, Json(fetch_material(&st, &id).await?)))
}

async fn fetch_material(st: &AppState, id: &str) -> AppResult<Material> {
    Ok(sqlx::query_as("SELECT * FROM materials WHERE id = ?").bind(id).fetch_one(&st.db).await?)
}

#[utoipa::path(get, path = "/api/v1/materials/{id}", tag = "inventory", params(("id" = String, Path)), responses((status = 200, body = Material), (status = 404)))]
pub async fn get_material(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<Material>> {
    Ok(Json(fetch_material(&st, &id).await?))
}

#[utoipa::path(delete, path = "/api/v1/materials/{id}", tag = "inventory", params(("id" = String, Path)), responses((status = 204), (status = 404)))]
pub async fn delete_material(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<StatusCode> {
    delete_row(&st, "materials", &id).await
}

async fn delete_row(st: &AppState, table: &'static str, id: &str) -> AppResult<StatusCode> {
    // `table` is always a compile-time literal from this module.
    let n = sqlx::query(&format!("DELETE FROM {table} WHERE id = ?")).bind(id).execute(&st.db).await?.rows_affected();
    if n == 0 { Err(AppError::NotFound) } else { Ok(StatusCode::NO_CONTENT) }
}

// ---------------- stock ----------------
#[derive(Deserialize, IntoParams)]
pub struct StockQuery { pub material_id: Option<String> }

#[utoipa::path(get, path = "/api/v1/stock-items", tag = "inventory", params(StockQuery), responses((status = 200, body = Vec<StockItem>)))]
pub async fn list_stock(State(st): State<AppState>, Query(q): Query<StockQuery>) -> AppResult<Json<Vec<StockItem>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM stock_items WHERE (?1 IS NULL OR material_id = ?1) ORDER BY created_at DESC")
        .bind(q.material_id).fetch_all(&st.db).await?))
}

#[utoipa::path(post, path = "/api/v1/stock-items", tag = "inventory", request_body = NewStockItem, responses((status = 201, body = StockItem)))]
pub async fn create_stock(State(st): State<AppState>, Json(b): Json<NewStockItem>) -> AppResult<(StatusCode, Json<StockItem>)> {
    let tech: String = sqlx::query_scalar("SELECT tech_type FROM materials WHERE id = ?").bind(&b.material_id)
        .fetch_optional(&st.db).await?.ok_or_else(|| AppError::BadRequest("unknown material_id".into()))?;
    let id = new_id();
    let t = now();
    sqlx::query("INSERT INTO stock_items (id, material_id, tech_type, variant, unit, initial_qty, remaining_qty, location, lot, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&b.material_id).bind(tech).bind(b.variant.to_string()).bind(&b.unit)
        .bind(b.initial_qty).bind(b.remaining_qty.unwrap_or(b.initial_qty)).bind(&b.location).bind(&b.lot).bind(&t).bind(&t)
        .execute(&st.db).await?;
    Ok((StatusCode::CREATED, Json(fetch_stock(&st, &id).await?)))
}

async fn fetch_stock(st: &AppState, id: &str) -> AppResult<StockItem> {
    Ok(sqlx::query_as("SELECT * FROM stock_items WHERE id = ?").bind(id).fetch_one(&st.db).await?)
}

#[utoipa::path(get, path = "/api/v1/stock-items/{id}", tag = "inventory", params(("id" = String, Path)), responses((status = 200, body = StockItem), (status = 404)))]
pub async fn get_stock(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<StockItem>> {
    Ok(Json(fetch_stock(&st, &id).await?))
}

#[utoipa::path(patch, path = "/api/v1/stock-items/{id}", tag = "inventory", params(("id" = String, Path)), request_body = UpdateStockItem, responses((status = 200, body = StockItem), (status = 404)))]
pub async fn update_stock(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<UpdateStockItem>) -> AppResult<Json<StockItem>> {
    let n = sqlx::query("UPDATE stock_items SET remaining_qty = COALESCE(?, remaining_qty), location = COALESCE(?, location), status = COALESCE(?, status), updated_at = ? WHERE id = ?")
        .bind(b.remaining_qty).bind(b.location).bind(b.status).bind(now()).bind(&id).execute(&st.db).await?.rows_affected();
    if n == 0 { return Err(AppError::NotFound); }
    Ok(Json(fetch_stock(&st, &id).await?))
}

#[utoipa::path(delete, path = "/api/v1/stock-items/{id}", tag = "inventory", params(("id" = String, Path)), responses((status = 204), (status = 404)))]
pub async fn delete_stock(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<StatusCode> {
    delete_row(&st, "stock_items", &id).await
}

// ---------------- machines & bays ----------------
#[utoipa::path(get, path = "/api/v1/machines", tag = "machines", responses((status = 200, body = Vec<Machine>)))]
pub async fn list_machines(State(st): State<AppState>) -> AppResult<Json<Vec<Machine>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM machines ORDER BY name").fetch_all(&st.db).await?))
}

pub async fn fetch_machine(st: &AppState, id: &str) -> AppResult<Machine> {
    Ok(sqlx::query_as("SELECT * FROM machines WHERE id = ?").bind(id).fetch_one(&st.db).await?)
}

#[utoipa::path(post, path = "/api/v1/machines", tag = "machines", request_body = NewMachine, responses((status = 201, body = Machine)))]
pub async fn create_machine(State(st): State<AppState>, Json(b): Json<NewMachine>) -> AppResult<(StatusCode, Json<Machine>)> {
    let adapter = crate::adapters::AdapterManager::build(&b.adapter_kind, &b.connection)
        .ok_or_else(|| AppError::BadRequest(format!("unknown adapter_kind '{}'", b.adapter_kind)))?;
    let id = new_id();
    let t = now();
    sqlx::query("INSERT INTO machines (id, tech_type, name, adapter_kind, connection, capabilities, registry_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&b.tech_type).bind(&b.name).bind(&b.adapter_kind).bind(b.connection.to_string())
        .bind(b.capabilities.to_string()).bind(&b.registry_id).bind(&t).bind(&t).execute(&st.db).await?;
    st.adapters.start(id.clone(), adapter);
    // Picking a registry model at creation copies its capabilities and attaches its profiles.
    if let Some(rid) = &b.registry_id {
        if let Err(e) = crate::registry::link_machine(&st.db, &id, Some(rid)).await { tracing::warn!(machine = %id, registry_id = %rid, "could not link registry model: {e}"); }
    }
    Ok((StatusCode::CREATED, Json(fetch_machine(&st, &id).await?)))
}

#[utoipa::path(get, path = "/api/v1/machines/{id}", tag = "machines", params(("id" = String, Path)), responses((status = 200, body = Machine), (status = 404)))]
pub async fn get_machine(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<Machine>> {
    Ok(Json(fetch_machine(&st, &id).await?))
}

#[utoipa::path(delete, path = "/api/v1/machines/{id}", tag = "machines", params(("id" = String, Path)), responses((status = 204), (status = 404)))]
pub async fn delete_machine(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<StatusCode> {
    let r = delete_row(&st, "machines", &id).await?;
    st.adapters.stop(&id);
    Ok(r)
}

#[utoipa::path(get, path = "/api/v1/machines/{id}/bays", tag = "machines", params(("id" = String, Path)), responses((status = 200, body = Vec<BayView>)))]
pub async fn list_bays(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<Vec<BayView>>> {
    let bays: Vec<MaterialBay> = sqlx::query_as("SELECT * FROM material_bays WHERE machine_id = ? ORDER BY unit_index, slot_index").bind(id).fetch_all(&st.db).await?;
    let mut out = Vec::with_capacity(bays.len());
    for bay in bays {
        let assigned = match &bay.stock_item_id {
            None => None,
            Some(sid) => sqlx::query_as::<_, AssignedStock>(
                "SELECT s.id AS stock_item_id, m.id AS material_id, TRIM(m.brand || ' ' || m.name) AS material_name, m.material_class,
                        json_extract(s.variant, '$.color_hex') AS color_hex, s.remaining_qty, s.initial_qty, s.unit
                 FROM stock_items s JOIN materials m ON m.id = s.material_id WHERE s.id = ?").bind(sid).fetch_optional(&st.db).await?,
        };
        out.push(BayView { bay, assigned });
    }
    Ok(Json(out))
}

#[utoipa::path(put, path = "/api/v1/machines/{id}/bays/{unit}/{slot}", tag = "machines",
    params(("id" = String, Path), ("unit" = i64, Path), ("slot" = i64, Path)), request_body = AssignBay, responses((status = 200, body = MaterialBay)))]
pub async fn assign_bay(State(st): State<AppState>, Path((id, unit, slot)): Path<(String, i64, i64)>, Json(b): Json<AssignBay>) -> AppResult<Json<MaterialBay>> {
    fetch_machine(&st, &id).await?;
    let (state, snapshot) = match &b.stock_item_id {
        None => ("empty", json!({})),
        Some(sid) => {
            let row: Option<(String, String, String, f64)> = sqlx::query_as(
                "SELECT m.material_class, m.name, s.variant, s.remaining_qty FROM stock_items s JOIN materials m ON m.id = s.material_id WHERE s.id = ?")
                .bind(sid).fetch_optional(&st.db).await?;
            let (class, name, variant, rem) = row.ok_or_else(|| AppError::BadRequest("unknown stock_item_id".into()))?;
            let v: Value = serde_json::from_str(&variant).unwrap_or_default();
            ("loaded", json!({ "material_class": class, "name": name, "color_hex": v.get("color_hex"), "remaining": rem }))
        }
    };
    if let Some(sid) = &b.stock_item_id {
        // a physical spool can only be in one slot: unload it from wherever else it was
        sqlx::query("UPDATE material_bays SET stock_item_id = NULL, state = 'empty', material_snapshot = '{}', updated_at = ? WHERE stock_item_id = ? AND NOT (machine_id = ? AND unit_index = ? AND slot_index = ?)")
            .bind(now()).bind(sid).bind(&id).bind(unit).bind(slot).execute(&st.db).await?;
    }
    sqlx::query("INSERT INTO material_bays (id, machine_id, unit_index, slot_index, stock_item_id, state, material_snapshot, updated_at) VALUES (?,?,?,?,?,?,?,?)
        ON CONFLICT(machine_id, unit_index, slot_index) DO UPDATE SET stock_item_id = excluded.stock_item_id, state = excluded.state, material_snapshot = excluded.material_snapshot, updated_at = excluded.updated_at")
        .bind(new_id()).bind(&id).bind(unit).bind(slot).bind(&b.stock_item_id).bind(state).bind(snapshot.to_string()).bind(now())
        .execute(&st.db).await?;
    Ok(Json(sqlx::query_as("SELECT * FROM material_bays WHERE machine_id = ? AND unit_index = ? AND slot_index = ?")
        .bind(id).bind(unit).bind(slot).fetch_one(&st.db).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct CommandRequest { pub action: Command }

#[derive(Serialize, ToSchema)]
pub struct CommandAccepted { pub accepted: bool, pub action: Command }

/// Send pause / resume / cancel to the printer's current job.
///
/// `202` means the command was handed to the printer, **not** that it has taken effect: watch `/ws/cockpit`
/// for the resulting state (some printers take about a minute). `409` when the action does not fit the
/// job's current state or another command was sent less than 10 s ago. `cancel` cannot be undone.
#[utoipa::path(post, path = "/api/v1/machines/{id}/commands", tag = "machines", params(("id" = String, Path)), request_body = CommandRequest,
    responses((status = 202, body = CommandAccepted), (status = 404), (status = 409), (status = 502)))]
pub async fn send_command(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<CommandRequest>) -> AppResult<(StatusCode, Json<CommandAccepted>)> {
    fetch_machine(&st, &id).await?;
    match st.adapters.command(&id, b.action).await {
        Ok(()) => Ok((StatusCode::ACCEPTED, Json(CommandAccepted { accepted: true, action: b.action }))),
        Err(e @ (CommandError::NotApplicable(_) | CommandError::TooSoon(_))) => Err(AppError::Conflict(e.to_string())),
        Err(e @ CommandError::NoAdapter) => Err(AppError::Unavailable(e.to_string())),
        Err(CommandError::Adapter(e)) => Err(AppError::Unavailable(e.to_string())),
    }
}

// ---------------- jobs ----------------
#[derive(Deserialize, IntoParams)]
pub struct JobQuery { pub machine_id: Option<String>, pub state: Option<String> }

#[utoipa::path(get, path = "/api/v1/jobs", tag = "jobs", params(JobQuery), responses((status = 200, body = Vec<Job>)))]
pub async fn list_jobs(State(st): State<AppState>, Query(q): Query<JobQuery>) -> AppResult<Json<Vec<Job>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM jobs WHERE (?1 IS NULL OR machine_id = ?1) AND (?2 IS NULL OR state = ?2) ORDER BY created_at DESC")
        .bind(q.machine_id).bind(q.state).fetch_all(&st.db).await?))
}

async fn fetch_job(st: &AppState, id: &str) -> AppResult<Job> {
    Ok(sqlx::query_as("SELECT * FROM jobs WHERE id = ?").bind(id).fetch_one(&st.db).await?)
}

#[utoipa::path(post, path = "/api/v1/jobs", tag = "jobs", request_body = NewJob, responses((status = 201, body = Job)))]
pub async fn create_job(State(st): State<AppState>, Json(b): Json<NewJob>) -> AppResult<(StatusCode, Json<Job>)> {
    let m = fetch_machine(&st, &b.machine_id).await.map_err(|_| AppError::BadRequest("unknown machine_id".into()))?;
    let id = new_id();
    sqlx::query("INSERT INTO jobs (id, machine_id, tech_type, name, planned_materials, created_at) VALUES (?,?,?,?,?,?)")
        .bind(&id).bind(&b.machine_id).bind(m.tech_type).bind(&b.name)
        .bind(serde_json::to_string(&b.planned_materials).unwrap()).bind(now()).execute(&st.db).await?;
    Ok((StatusCode::CREATED, Json(fetch_job(&st, &id).await?)))
}

#[utoipa::path(get, path = "/api/v1/jobs/{id}", tag = "jobs", params(("id" = String, Path)), responses((status = 200, body = Job), (status = 404)))]
pub async fn get_job(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<Job>> {
    Ok(Json(fetch_job(&st, &id).await?))
}

async fn bay_contents(st: &AppState, machine_id: &str) -> AppResult<Vec<BayContents>> {
    type BayRow = (i64, i64, Option<String>, Option<String>, Option<f64>);
    let rows: Vec<BayRow> = sqlx::query_as(
        "SELECT b.unit_index, b.slot_index, m.material_class, s.variant, s.remaining_qty
         FROM material_bays b LEFT JOIN stock_items s ON s.id = b.stock_item_id LEFT JOIN materials m ON m.id = s.material_id
         WHERE b.machine_id = ? ORDER BY b.unit_index, b.slot_index").bind(machine_id).fetch_all(&st.db).await?;
    Ok(rows.into_iter().map(|(u, s, class, variant, rem)| BayContents {
        unit_index: u, slot_index: s, material_class: class, remaining: rem,
        color_hex: variant.and_then(|v| serde_json::from_str::<Value>(&v).ok()).and_then(|v| v.get("color_hex").and_then(Value::as_str).map(str::to_owned)),
    }).collect())
}

#[utoipa::path(get, path = "/api/v1/jobs/{id}/material-check", tag = "jobs", params(("id" = String, Path)), responses((status = 200, body = Vec<MaterialCheckLine>)))]
pub async fn material_check(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<Json<Vec<MaterialCheckLine>>> {
    let job = fetch_job(&st, &id).await?;
    let planned: Vec<PlannedMaterial> = serde_json::from_value(job.planned_materials).unwrap_or_default();
    let bays = bay_contents(&st, &job.machine_id).await?;
    Ok(Json(domain::check_materials(&planned, &bays)))
}

// ---------------- profiles ----------------
#[derive(Deserialize, IntoParams)]
pub struct ProfileQuery { pub material_id: Option<String>, pub machine_id: Option<String> }

#[utoipa::path(get, path = "/api/v1/profiles", tag = "profiles", params(ProfileQuery), responses((status = 200, body = Vec<Profile>)))]
pub async fn list_profiles(State(st): State<AppState>, Query(q): Query<ProfileQuery>) -> AppResult<Json<Vec<Profile>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM profiles WHERE (?1 IS NULL OR material_id = ?1) AND (?2 IS NULL OR machine_id = ?2) ORDER BY name")
        .bind(q.material_id).bind(q.machine_id).fetch_all(&st.db).await?))
}

#[utoipa::path(post, path = "/api/v1/profiles", tag = "profiles", request_body = NewProfile, responses((status = 201, body = Profile), (status = 400)))]
pub async fn create_profile(State(st): State<AppState>, Json(b): Json<NewProfile>) -> AppResult<(StatusCode, Json<Profile>)> {
    if b.machine_id.is_some() == b.machine_match.is_some() {
        return Err(AppError::BadRequest("set exactly one of machine_id or machine_match".into()));
    }
    let id = new_id();
    let t = now();
    sqlx::query("INSERT INTO profiles (id, tech_type, name, material_id, machine_id, machine_match, environment, settings, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&b.tech_type).bind(&b.name).bind(&b.material_id).bind(&b.machine_id)
        .bind(b.machine_match.as_ref().map(Value::to_string)).bind(b.environment.to_string()).bind(b.settings.to_string()).bind(&t).bind(&t)
        .execute(&st.db).await?;
    Ok((StatusCode::CREATED, Json(sqlx::query_as("SELECT * FROM profiles WHERE id = ?").bind(id).fetch_one(&st.db).await?)))
}

#[utoipa::path(delete, path = "/api/v1/profiles/{id}", tag = "profiles", params(("id" = String, Path)), responses((status = 204), (status = 404)))]
pub async fn delete_profile(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<StatusCode> {
    delete_row(&st, "profiles", &id).await
}

#[derive(Deserialize, IntoParams)]
pub struct MatchQuery {
    pub machine_id: String,
    pub material_id: String,
    pub ambient_temp_c: Option<f64>,
    pub humidity_pct: Option<f64>,
    pub enclosure_closed: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub struct ProfileMatch { pub profile: Profile, pub score: u32, pub reason: String }

/// Best profiles for a machine + material, ranked: machine-specific beats capability match; better environment fit wins ties.
#[utoipa::path(get, path = "/api/v1/profiles/match", tag = "profiles", params(MatchQuery), responses((status = 200, body = Vec<ProfileMatch>)))]
pub async fn match_profiles(State(st): State<AppState>, Query(q): Query<MatchQuery>) -> AppResult<Json<Vec<ProfileMatch>>> {
    let m = fetch_machine(&st, &q.machine_id).await?;
    let caps = MachineCaps { id: m.id.clone(), tech_type: m.tech_type.clone(), capabilities: m.capabilities.clone() };
    let candidates: Vec<Profile> = sqlx::query_as("SELECT * FROM profiles WHERE material_id = ? AND (machine_id = ? OR machine_id IS NULL)")
        .bind(&q.material_id).bind(&q.machine_id).fetch_all(&st.db).await?;
    let mut out: Vec<ProfileMatch> = candidates.into_iter().filter_map(|p| {
        let (base, reason) = match (&p.machine_id, &p.machine_match) {
            (Some(_), _) => (100, "machine-specific"),
            (None, Some(f)) if domain::machine_matches(f, &caps) => (50, "capability match"),
            _ => return None,
        };
        let env = domain::environment_score(&p.environment, q.ambient_temp_c, q.humidity_pct, q.enclosure_closed)?;
        Some(ProfileMatch { score: base + env, reason: reason.into(), profile: p })
    }).collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.profile.name.cmp(&b.profile.name)));
    Ok(Json(out))
}

// ---------------- tokens ----------------
#[utoipa::path(get, path = "/api/v1/tokens", tag = "developer", responses((status = 200, body = Vec<ApiToken>)))]
pub async fn list_tokens(State(st): State<AppState>) -> AppResult<Json<Vec<ApiToken>>> {
    Ok(Json(sqlx::query_as("SELECT id, name, prefix, scopes, created_at, last_used_at FROM api_tokens ORDER BY created_at DESC").fetch_all(&st.db).await?))
}

#[utoipa::path(post, path = "/api/v1/tokens", tag = "developer", request_body = NewToken, responses((status = 201, body = CreatedToken)))]
pub async fn create_token(State(st): State<AppState>, Json(b): Json<NewToken>) -> AppResult<(StatusCode, Json<CreatedToken>)> {
    let secret = format!("sr_{}", hex::encode(rand::random::<[u8; 24]>()));
    let id = new_id();
    let prefix = secret[..9].to_owned();
    sqlx::query("INSERT INTO api_tokens (id, name, prefix, token_hash, created_at) VALUES (?,?,?,?,?)")
        .bind(&id).bind(&b.name).bind(&prefix).bind(hash_token(&secret)).bind(now()).execute(&st.db).await?;
    let token: ApiToken = sqlx::query_as("SELECT id, name, prefix, scopes, created_at, last_used_at FROM api_tokens WHERE id = ?").bind(id).fetch_one(&st.db).await?;
    Ok((StatusCode::CREATED, Json(CreatedToken { token, secret })))
}

#[utoipa::path(delete, path = "/api/v1/tokens/{id}", tag = "developer", params(("id" = String, Path)), responses((status = 204), (status = 404)))]
pub async fn delete_token(State(st): State<AppState>, Path(id): Path<String>) -> AppResult<StatusCode> {
    delete_row(&st, "api_tokens", &id).await
}
