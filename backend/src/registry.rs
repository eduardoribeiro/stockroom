//! openmakerdb registry import.
//!
//! A bundle (`fdm.json` / `all.json`) is stored as the single `registry_snapshot` row, then *applied*:
//! materials are upserted by `registry_id`; capability-match profiles are upserted by `registry_id`;
//! machine-specific profiles are upserted once per local machine linked to that registry model.
//! Applying is idempotent, so it is simply re-run when a machine gets linked. Machines are never created
//! from the registry — they are the user's own printers — only linked to a registry model.

use axum::{extract::{DefaultBodyLimit, Path, State}, routing::{get, patch, post}, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashMap;
use utoipa::ToSchema;

use crate::{error::{AppError, AppResult}, state::{new_id, now, AppState}};

pub const DEFAULT_URL: &str = "https://eduardoribeiro.github.io/openmakerdb/v1";
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub fn registry_url() -> String {
    std::env::var("STOCKROOM_REGISTRY_URL").unwrap_or_else(|_| DEFAULT_URL.into()).trim_end_matches('/').to_owned()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/registry", get(status))
        .route("/registry/sync", post(sync))
        .route("/registry/import", post(import).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/machines/{id}/registry", patch(link))
}

// ---------------- bundle ----------------

#[derive(Debug, Default, Deserialize)]
struct Bundle {
    #[serde(default)] version: i64,
    #[serde(default)] brands: Vec<Value>,
    #[serde(default)] machines: Vec<Value>,
    #[serde(default)] materials: Vec<Value>,
    #[serde(default)] profiles: Vec<Value>,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> { v.get(k).and_then(Value::as_str) }

fn parse(body: &str) -> AppResult<Bundle> {
    let b: Bundle = serde_json::from_str(body).map_err(|e| AppError::BadRequest(format!("not a registry bundle: {e}")))?;
    if !matches!(b.version, 1 | 2) { return Err(AppError::BadRequest(format!("unsupported registry bundle version {}", b.version))); }
    for (what, list) in [("brand", &b.brands), ("machine", &b.machines), ("material", &b.materials), ("profile", &b.profiles)] {
        if list.iter().any(|x| s(x, "id").is_none()) { return Err(AppError::BadRequest(format!("a {what} has no id"))); }
    }
    Ok(b)
}

fn brand_names(b: &Bundle) -> HashMap<&str, &str> {
    b.brands.iter().filter_map(|x| Some((s(x, "id")?, s(x, "name")?))).collect()
}

/// A registry machine as stored in `machines.capabilities` (the registry object minus its identity fields).
fn capabilities(machine: &Value) -> Value {
    let mut m = machine.as_object().cloned().unwrap_or_default();
    for k in ["schema_version", "id", "name", "brand_id"] { m.remove(k); }
    Value::Object(m)
}

// ---------------- apply ----------------

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Skipped { pub kind: String, pub id: String, pub reason: String }

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct ImportReport {
    pub materials_created: u32,
    pub materials_updated: u32,
    pub profiles_created: u32,
    pub profiles_updated: u32,
    /// Records not applied (other technologies, or profiles for machine models no local machine is linked to).
    pub skipped: Vec<Skipped>,
}

async fn apply(db: &SqlitePool, b: &Bundle) -> AppResult<ImportReport> {
    let mut r = ImportReport::default();
    let t = now();
    let brands = brand_names(b);
    let mut tx = db.begin().await?;

    // materials: registry id -> local id
    let mut local: HashMap<String, (String, String)> = HashMap::new(); // registry id -> (local id, tech_type)
    for m in &b.materials {
        let rid = s(m, "id").unwrap();
        let tech = s(m, "tech_type").unwrap_or("fdm");
        if !matches!(tech, "fdm" | "sla") { r.skipped.push(Skipped { kind: "material".into(), id: rid.into(), reason: format!("{tech} is not supported yet") }); continue; }
        let mut specs = m.get("specs").and_then(Value::as_object).cloned().unwrap_or_default();
        if let Some(v) = m.get("variants") { specs.insert("variants".into(), v.clone()); }
        let brand = s(m, "brand_id").and_then(|id| brands.get(id).copied()).unwrap_or_else(|| s(m, "brand_id").unwrap_or(""));
        let args = (s(m, "material_class").unwrap_or("OTHER"), brand, s(m, "name").unwrap_or(rid), Value::Object(specs).to_string(), m.get("provenance").map(Value::to_string));
        let existing: Option<String> = sqlx::query_scalar("SELECT id FROM materials WHERE registry_id = ?").bind(rid).fetch_optional(&mut *tx).await?;
        let id = match existing {
            Some(id) => {
                sqlx::query("UPDATE materials SET material_class=?, brand=?, name=?, specs=?, provenance=?, updated_at=? WHERE id=?")
                    .bind(args.0).bind(args.1).bind(args.2).bind(&args.3).bind(&args.4).bind(&t).bind(&id).execute(&mut *tx).await?;
                r.materials_updated += 1; id
            }
            None => {
                let id = new_id();
                sqlx::query("INSERT INTO materials (id, tech_type, material_class, brand, name, specs, registry_id, provenance, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
                    .bind(&id).bind(tech).bind(args.0).bind(args.1).bind(args.2).bind(&args.3).bind(rid).bind(&args.4).bind(&t).bind(&t).execute(&mut *tx).await?;
                r.materials_created += 1; id
            }
        };
        local.insert(rid.to_owned(), (id, tech.to_owned()));
    }

    // local machines by registry model
    let linked: Vec<(String, String)> = sqlx::query_as("SELECT id, registry_id FROM machines WHERE registry_id IS NOT NULL").fetch_all(&mut *tx).await?;
    for p in &b.profiles {
        let rid = s(p, "id").unwrap();
        let Some((material, tech)) = s(p, "material_id").and_then(|m| local.get(m)) else {
            r.skipped.push(Skipped { kind: "profile".into(), id: rid.into(), reason: "its material was not imported".into() }); continue;
        };
        let targets: Vec<Option<String>> = match s(p, "machine_id") {
            Some(model) => {
                let ids: Vec<Option<String>> = linked.iter().filter(|(_, reg)| reg == model).map(|(id, _)| Some(id.clone())).collect();
                if ids.is_empty() { r.skipped.push(Skipped { kind: "profile".into(), id: rid.into(), reason: format!("no machine is linked to {model}") }); continue; }
                ids
            }
            None => vec![None],
        };
        let name = s(p, "name").unwrap_or(rid);
        let env = p.get("environment").cloned().unwrap_or_else(|| json!({})).to_string();
        let settings = p.get("settings").cloned().unwrap_or_else(|| json!({})).to_string();
        let mm = p.get("machine_match").map(Value::to_string);
        for machine in targets {
            let existing: Option<String> = sqlx::query_scalar("SELECT id FROM profiles WHERE registry_id = ? AND machine_id IS ?").bind(rid).bind(&machine).fetch_optional(&mut *tx).await?;
            match existing {
                Some(id) => {
                    sqlx::query("UPDATE profiles SET name=?, material_id=?, machine_match=?, environment=?, settings=?, updated_at=? WHERE id=?")
                        .bind(name).bind(material).bind(&mm).bind(&env).bind(&settings).bind(&t).bind(id).execute(&mut *tx).await?;
                    r.profiles_updated += 1;
                }
                None => {
                    sqlx::query("INSERT INTO profiles (id, tech_type, name, material_id, machine_id, machine_match, environment, settings, source, registry_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,'registry',?,?,?)")
                        .bind(new_id()).bind(tech).bind(name).bind(material).bind(&machine).bind(if machine.is_some() { None } else { mm.clone() })
                        .bind(&env).bind(&settings).bind(rid).bind(&t).bind(&t).execute(&mut *tx).await?;
                    r.profiles_created += 1;
                }
            }
        }
    }
    tx.commit().await?;
    Ok(r)
}

async fn snapshot_body(db: &SqlitePool) -> AppResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT body FROM registry_snapshot WHERE id = 1").fetch_optional(db).await?)
}

async fn store_and_apply(db: &SqlitePool, source: &str, body: String) -> AppResult<ImportReport> {
    let bundle = parse(&body)?;
    let sha = hex::encode(Sha256::digest(body.as_bytes()));
    let report = apply(db, &bundle).await?;
    sqlx::query("INSERT INTO registry_snapshot (id, source, sha256, fetched_at, body) VALUES (1,?,?,?,?) ON CONFLICT(id) DO UPDATE SET source=excluded.source, sha256=excluded.sha256, fetched_at=excluded.fetched_at, body=excluded.body")
        .bind(source).bind(sha).bind(now()).bind(body).execute(db).await?;
    Ok(report)
}

// ---------------- fetching ----------------

/// Downloads `all.json` (FDM and resin) from `base` after reading `index.json`, and verifies it against the index's SHA-256.
pub async fn fetch(base: &str) -> AppResult<String> {
    let unavailable = |what: &str, e: &dyn std::fmt::Display| AppError::Unavailable(format!("{what}: {e}"));
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).user_agent("stockroom").build().map_err(|e| unavailable("http client", &e))?;
    let get = |url: String| {
        let client = client.clone();
        async move {
            let res = client.get(&url).send().await.map_err(|e| AppError::Unavailable(format!("{url}: {e}")))?;
            if !res.status().is_success() { return Err(AppError::Unavailable(format!("{url}: HTTP {}", res.status()))); }
            if res.content_length().is_some_and(|n| n as usize > MAX_BYTES) { return Err(AppError::Unavailable(format!("{url}: too large"))); }
            let bytes = res.bytes().await.map_err(|e| AppError::Unavailable(format!("{url}: {e}")))?;
            if bytes.len() > MAX_BYTES { return Err(AppError::Unavailable(format!("{url}: too large"))); }
            Ok(bytes)
        }
    };
    let index: Value = serde_json::from_slice(&get(format!("{base}/index.json")).await?).map_err(|e| unavailable("index.json", &e))?;
    let entry = index.pointer("/files/all.json").ok_or_else(|| AppError::Unavailable("index.json does not list all.json".into()))?;
    let want = s(entry, "sha256").ok_or_else(|| AppError::Unavailable("index.json has no checksum for all.json".into()))?;
    let bytes = get(format!("{base}/{}", s(entry, "path").unwrap_or("all.json"))).await?;
    let got = hex::encode(Sha256::digest(&bytes));
    if !got.eq_ignore_ascii_case(want) { return Err(AppError::Unavailable(format!("checksum mismatch for all.json (expected {want}, got {got})"))); }
    String::from_utf8(bytes.to_vec()).map_err(|e| unavailable("all.json", &e))
}

// ---------------- API ----------------

#[derive(Serialize, ToSchema)]
pub struct RegistryMachine { pub id: String, pub name: String, pub brand: String }

#[derive(Serialize, ToSchema)]
pub struct SnapshotInfo { pub source: String, pub sha256: String, pub fetched_at: String, pub counts: Map<String, Value> }

#[derive(Serialize, ToSchema)]
pub struct RegistryStatus { pub url: String, pub snapshot: Option<SnapshotInfo>, pub machines: Vec<RegistryMachine> }

/// Registry source, the last imported snapshot, and the machine models a local machine can be linked to.
#[utoipa::path(get, path = "/api/v1/registry", tag = "registry", responses((status = 200, body = RegistryStatus)))]
pub async fn status(State(st): State<AppState>) -> AppResult<Json<RegistryStatus>> {
    let row: Option<(String, String, String, String)> = sqlx::query_as("SELECT source, sha256, fetched_at, body FROM registry_snapshot WHERE id = 1").fetch_optional(&st.db).await?;
    let Some((source, sha256, fetched_at, body)) = row else { return Ok(Json(RegistryStatus { url: registry_url(), snapshot: None, machines: vec![] })) };
    let b = parse(&body)?;
    let brands = brand_names(&b);
    let machines = b.machines.iter().filter(|m| matches!(s(m, "tech_type"), Some("fdm" | "sla"))).map(|m| RegistryMachine {
        id: s(m, "id").unwrap().into(), name: s(m, "name").unwrap_or("").into(),
        brand: s(m, "brand_id").and_then(|i| brands.get(i)).map(|n| (*n).to_owned()).unwrap_or_default(),
    }).collect();
    let counts = [("materials", b.materials.len()), ("machines", b.machines.len()), ("profiles", b.profiles.len())].into_iter().map(|(k, n)| (k.to_owned(), json!(n))).collect();
    Ok(Json(RegistryStatus { url: registry_url(), snapshot: Some(SnapshotInfo { source, sha256, fetched_at, counts }), machines }))
}

/// Downloads the registry from `STOCKROOM_REGISTRY_URL`, verifies its checksum, and imports it.
#[utoipa::path(post, path = "/api/v1/registry/sync", tag = "registry", responses((status = 200, body = ImportReport), (status = 502)))]
pub async fn sync(State(st): State<AppState>) -> AppResult<Json<ImportReport>> {
    let url = registry_url();
    let body = fetch(&url).await?;
    Ok(Json(store_and_apply(&st.db, &url, body).await?))
}

/// Imports an `fdm.json` / `all.json` bundle uploaded by the user (for installs without internet access).
#[utoipa::path(post, path = "/api/v1/registry/import", tag = "registry", request_body = Object, responses((status = 200, body = ImportReport), (status = 400)))]
pub async fn import(State(st): State<AppState>, Json(bundle): Json<Value>) -> AppResult<Json<ImportReport>> {
    Ok(Json(store_and_apply(&st.db, "upload", bundle.to_string()).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct LinkRequest { /// A registry machine id, or null to unlink.
    pub registry_id: Option<String> }

/// Links a local machine to a registry model (copying its capabilities and attaching the model's profiles), or unlinks it.
#[utoipa::path(patch, path = "/api/v1/machines/{id}/registry", tag = "machines", params(("id" = String, Path)), request_body = LinkRequest,
    responses((status = 200, body = crate::models::Machine), (status = 400), (status = 404)))]
pub async fn link(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<LinkRequest>) -> AppResult<Json<crate::models::Machine>> {
    link_machine(&st.db, &id, b.registry_id.as_deref()).await?;
    Ok(Json(crate::api::fetch_machine(&st, &id).await?))
}

pub async fn link_machine(db: &SqlitePool, machine: &str, registry_id: Option<&str>) -> AppResult<()> {
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM machines WHERE id = ?").bind(machine).fetch_optional(db).await?;
    if exists.is_none() { return Err(AppError::NotFound); }
    let snapshot = match snapshot_body(db).await? { Some(b) => Some(parse(&b)?), None => None };
    let caps = match registry_id {
        Some(rid) => {
            let b = snapshot.as_ref().ok_or_else(|| AppError::BadRequest("import the registry first (Settings → Registry)".into()))?;
            let m = b.machines.iter().find(|m| s(m, "id") == Some(rid)).ok_or_else(|| AppError::BadRequest(format!("unknown registry machine '{rid}'")))?;
            Some(capabilities(m))
        }
        None => None,
    };
    let t = now();
    // Profiles that came from the registry for this machine belong to the old link; drop them, then re-attach.
    sqlx::query("DELETE FROM profiles WHERE machine_id = ? AND source = 'registry' AND registry_id IS NOT NULL AND registry_id NOT LIKE 'orca:%'").bind(machine).execute(db).await?;
    match caps {
        Some(c) => sqlx::query("UPDATE machines SET registry_id=?, capabilities=?, updated_at=? WHERE id=?").bind(registry_id).bind(c.to_string()).bind(&t).bind(machine).execute(db).await?,
        None => sqlx::query("UPDATE machines SET registry_id=NULL, updated_at=? WHERE id=?").bind(&t).bind(machine).execute(db).await?,
    };
    if let Some(b) = &snapshot { apply(db, b).await?; }
    Ok(())
}
