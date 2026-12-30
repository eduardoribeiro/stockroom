//! Import filament profiles from SimplyPrint's `slicer-profiles-db` (OrcaSlicer flavour).
//!
//! Orca names its per-printer filament profiles `<Filament> @<Printer>-all.json`, so the printer is matched on the
//! file name and only the matching files are downloaded. Each profile becomes a Stockroom profile on the chosen local
//! machine, and its filament becomes (or reuses) a material. Records carry `registry_id = "orca:<vendor>:<name>"` and
//! a `provenance` naming the source and its licence situation. This is a separate source from the CC0 openmakerdb
//! registry on purpose: the upstream data is derived from OrcaSlicer's AGPL-3.0 profiles and the SimplyPrint repo
//! publishes no licence of its own.

use axum::{extract::State, routing::post, Json, Router};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::{error::{AppError, AppResult}, registry::{ImportReport, Skipped}, state::{new_id, now, AppState}};

pub const DEFAULT_API: &str = "https://api.github.com";
const REPO_PATH: &str = "repos/SimplyPrint/slicer-profiles-db/contents/profiles/orcaslicer";
const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: usize = 1024 * 1024;
const LICENSE_NOTE: &str = "OrcaSlicer profiles (AGPL-3.0), via SimplyPrint/slicer-profiles-db, which states no licence of its own";

pub fn router() -> Router<AppState> {
    Router::new().route("/slicer-profiles/search", post(search)).route("/slicer-profiles/import", post(import))
}

fn api_base() -> String {
    std::env::var("STOCKROOM_SLICER_PROFILES_API").unwrap_or_else(|_| DEFAULT_API.into()).trim_end_matches('/').to_owned()
}

/// Vendor and printer names end up in a URL path and in record ids: allow plain names only.
fn clean(what: &str, s: &str) -> AppResult<String> {
    let s = s.trim();
    let ok = !s.is_empty() && s.len() <= 80 && !s.contains("..") && s.chars().all(|c| c.is_alphanumeric() || " _.-+()".contains(c));
    if ok { Ok(s.to_owned()) } else { Err(AppError::BadRequest(format!("invalid {what}"))) }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Candidate {
    /// File name in the upstream repository.
    pub file: String,
    /// Profile name, e.g. `CR-PLA @K2 Plus`.
    pub name: String,
    /// Filament name without the printer, e.g. `CR-PLA`.
    pub base: String,
}

struct Listed { candidate: Candidate, url: String }

/// `"CR-PLA @K2 Plus-all.json"` -> (`CR-PLA @K2 Plus`, `CR-PLA`, `K2 Plus`)
fn split_name(file: &str) -> Option<(String, String, String)> {
    let stem = file.strip_suffix(".json")?;
    let stem = stem.strip_suffix("-all").unwrap_or(stem);
    let (base, printer) = stem.rsplit_once('@')?;
    Some((stem.trim().to_owned(), base.trim().to_owned(), printer.trim().to_owned()))
}

fn client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).user_agent("stockroom").build()
        .map_err(|e| AppError::Unavailable(format!("http client: {e}")))
}

/// Download links must stay on the API's own host or GitHub's raw host.
fn allowed_download(api: &reqwest::Url, link: &reqwest::Url) -> bool {
    link.host_str() == api.host_str() && link.port() == api.port() || link.host_str() == Some("raw.githubusercontent.com")
}

async fn list(vendor: &str, printer: &str) -> AppResult<Vec<Listed>> {
    let mut url = reqwest::Url::parse(&format!("{}/{REPO_PATH}", api_base())).map_err(|e| AppError::Unavailable(format!("bad API url: {e}")))?;
    url.path_segments_mut().map_err(|_| AppError::Unavailable("bad API url".into()))?.push(vendor).push("filament");
    url.query_pairs_mut().append_pair("ref", "main");
    let res = client()?.get(url.clone()).header("accept", "application/vnd.github+json").send().await.map_err(|e| AppError::Unavailable(format!("{url}: {e}")))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND { return Err(AppError::BadRequest(format!("no OrcaSlicer filament profiles for vendor '{vendor}'"))); }
    if !res.status().is_success() { return Err(AppError::Unavailable(format!("{url}: HTTP {}", res.status()))); }
    let items: Vec<Value> = res.json().await.map_err(|e| AppError::Unavailable(format!("{url}: {e}")))?;
    let wanted = printer.to_lowercase();
    Ok(items.iter().filter_map(|i| {
        let file = i.get("name")?.as_str()?;
        let (name, base, p) = split_name(file)?;
        if p.to_lowercase() != wanted { return None; }
        let link = i.get("download_url")?.as_str()?;
        if !allowed_download(&url, &reqwest::Url::parse(link).ok()?) { return None; }
        Some(Listed { candidate: Candidate { file: file.to_owned(), name, base }, url: link.to_owned() })
    }).collect())
}

// ---------------- parsing ----------------

fn version_key(v: &str) -> Vec<u32> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() }

/// The newest version's value of a setting (`settings[key]` maps release version -> value).
fn latest<'a>(settings: &'a Value, key: &str) -> Option<&'a Value> {
    let by_version = settings.get(key)?.as_object()?;
    by_version.iter().max_by_key(|(v, _)| version_key(v)).map(|(_, val)| val)
}
fn text(v: &Value) -> Option<String> {
    match v { Value::Array(a) => a.first().and_then(text), Value::String(s) if !s.is_empty() => Some(s.clone()), _ => None }
}
fn num(settings: &Value, key: &str) -> Option<f64> { latest(settings, key).and_then(text)?.trim().parse().ok().filter(|n: &f64| n.is_finite()) }
fn txt(settings: &Value, key: &str) -> Option<String> { latest(settings, key).and_then(text) }

#[derive(Debug)]
struct Parsed { material_class: String, brand: String, upstream_id: Option<String>, specs: Value, settings: Value }

fn parse_filament(doc: &Value) -> Result<Parsed, String> {
    let s = doc.get("settings").filter(|s| s.is_object()).ok_or("no settings")?;
    let class = doc.get("filament_type").and_then(Value::as_str).map(str::to_owned).or_else(|| txt(s, "filament_type")).ok_or("no filament type")?;
    let brand = txt(s, "filament_vendor").or_else(|| doc.get("vendor").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default();
    let mut specs = Map::new();
    if let Some(d) = num(s, "filament_diameter") { specs.insert("diameter_mm".into(), json!(d)); }
    if let Some(d) = num(s, "filament_density") { specs.insert("density_g_cm3".into(), json!(d)); }
    let mut set = Map::new();
    let mut put = |k: &str, v: Option<f64>| if let Some(v) = v { set.insert(k.into(), json!(v)); };
    put("nozzle_temp_c", num(s, "nozzle_temperature"));
    put("nozzle_temp_first_layer_c", num(s, "nozzle_temperature_initial_layer"));
    // Orca keeps one bed temperature per plate type; the high-temperature (smooth PEI) plate is the usual default.
    put("bed_temp_c", ["hot_plate_temp", "textured_plate_temp", "eng_plate_temp", "cool_plate_temp"].iter().find_map(|k| num(s, k)));
    put("part_fan_pct", num(s, "fan_max_speed"));
    put("max_volumetric_speed_mm3_s", num(s, "filament_max_volumetric_speed"));
    put("flow_ratio", num(s, "filament_flow_ratio"));
    put("pressure_advance", num(s, "pressure_advance"));
    if set.is_empty() { return Err("no usable settings".into()); }
    Ok(Parsed {
        material_class: class.to_uppercase(), brand,
        upstream_id: doc.get("filament_id").and_then(Value::as_str).map(str::to_owned),
        specs: Value::Object(specs), settings: Value::Object(set),
    })
}

// ---------------- API ----------------

#[derive(Deserialize, ToSchema)]
pub struct SearchRequest { pub vendor: String, pub printer: String }

/// Lists the OrcaSlicer filament profiles that SimplyPrint's database has for a vendor's printer, without importing.
#[utoipa::path(post, path = "/api/v1/slicer-profiles/search", tag = "registry", request_body = SearchRequest,
    responses((status = 200, body = Vec<Candidate>), (status = 400), (status = 502)))]
pub async fn search(Json(b): Json<SearchRequest>) -> AppResult<Json<Vec<Candidate>>> {
    let (vendor, printer) = (clean("vendor", &b.vendor)?, clean("printer", &b.printer)?);
    let mut found: Vec<Candidate> = list(&vendor, &printer).await?.into_iter().map(|l| l.candidate).collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(found))
}

#[derive(Deserialize, ToSchema)]
pub struct SlicerImportRequest {
    pub machine_id: String,
    pub vendor: String,
    pub printer: String,
    /// File names from `search`; omit to import every match.
    pub files: Option<Vec<String>>,
}

/// Imports OrcaSlicer filament profiles for a printer onto a local machine. Re-importing updates them in place.
#[utoipa::path(post, path = "/api/v1/slicer-profiles/import", tag = "registry", request_body = SlicerImportRequest,
    responses((status = 200, body = ImportReport), (status = 400), (status = 404), (status = 502)))]
pub async fn import(State(st): State<AppState>, Json(b): Json<SlicerImportRequest>) -> AppResult<Json<ImportReport>> {
    let (vendor, printer) = (clean("vendor", &b.vendor)?, clean("printer", &b.printer)?);
    let tech: Option<String> = sqlx::query_scalar("SELECT tech_type FROM machines WHERE id = ?").bind(&b.machine_id).fetch_optional(&st.db).await?;
    let tech = tech.ok_or(AppError::NotFound)?;
    let mut picked = list(&vendor, &printer).await?;
    if let Some(files) = &b.files { picked.retain(|l| files.contains(&l.candidate.file)); }
    if picked.is_empty() { return Err(AppError::BadRequest("no matching profiles".into())); }
    if picked.len() > MAX_FILES { return Err(AppError::BadRequest(format!("{} profiles match; select at most {MAX_FILES}", picked.len()))); }

    let http = client()?;
    let docs: Vec<(Candidate, Result<Value, String>)> = stream::iter(picked).map(|l| {
        let http = http.clone();
        async move {
            let r = async {
                let res = http.get(&l.url).send().await.map_err(|e| e.to_string())?;
                if !res.status().is_success() { return Err(format!("HTTP {}", res.status())); }
                let bytes = res.bytes().await.map_err(|e| e.to_string())?;
                if bytes.len() > MAX_FILE_BYTES { return Err("file too large".into()); }
                serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())
            }.await;
            (l.candidate, r)
        }
    }).buffer_unordered(6).collect().await;

    let mut report = ImportReport::default();
    for (c, doc) in docs {
        let parsed = match doc.and_then(|d| parse_filament(&d)) {
            Ok(p) => p,
            Err(why) => { report.skipped.push(Skipped { kind: "profile".into(), id: c.name, reason: why }); continue; }
        };
        store(&st.db, &vendor, &tech, &b.machine_id, &c, &parsed, &mut report).await?;
    }
    report.skipped.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Json(report))
}

async fn store(db: &SqlitePool, vendor: &str, tech: &str, machine: &str, c: &Candidate, p: &Parsed, r: &mut ImportReport) -> AppResult<()> {
    let t = now();
    let mut tx = db.begin().await?;
    let mat_rid = format!("orca:{vendor}:{}", c.base);
    let provenance = json!({"source": "simplyprint/slicer-profiles-db (orcaslicer)", "upstream_id": p.upstream_id, "license": LICENSE_NOTE, "last_synced": &t[..10]}).to_string();
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM materials WHERE registry_id = ?").bind(&mat_rid).fetch_optional(&mut *tx).await?;
    let material = match existing {
        Some(id) => {
            sqlx::query("UPDATE materials SET material_class=?, brand=?, specs=?, provenance=?, updated_at=? WHERE id=?")
                .bind(&p.material_class).bind(&p.brand).bind(p.specs.to_string()).bind(&provenance).bind(&t).bind(&id).execute(&mut *tx).await?;
            r.materials_updated += 1; id
        }
        None => {
            let id = new_id();
            sqlx::query("INSERT INTO materials (id, tech_type, material_class, brand, name, specs, registry_id, provenance, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
                .bind(&id).bind(tech).bind(&p.material_class).bind(&p.brand).bind(&c.base).bind(p.specs.to_string()).bind(&mat_rid).bind(&provenance).bind(&t).bind(&t).execute(&mut *tx).await?;
            r.materials_created += 1; id
        }
    };
    let prof_rid = format!("orca:{vendor}:{}", c.name);
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM profiles WHERE registry_id = ? AND machine_id = ?").bind(&prof_rid).bind(machine).fetch_optional(&mut *tx).await?;
    match existing {
        Some(id) => {
            sqlx::query("UPDATE profiles SET name=?, material_id=?, settings=?, updated_at=? WHERE id=?")
                .bind(&c.name).bind(&material).bind(p.settings.to_string()).bind(&t).bind(id).execute(&mut *tx).await?;
            r.profiles_updated += 1;
        }
        None => {
            sqlx::query("INSERT INTO profiles (id, tech_type, name, material_id, machine_id, machine_match, environment, settings, source, registry_id, created_at, updated_at) VALUES (?,?,?,?,?,NULL,'{}',?,'registry',?,?,?)")
                .bind(new_id()).bind(tech).bind(&c.name).bind(&material).bind(machine).bind(p.settings.to_string()).bind(&prof_rid).bind(&t).bind(&t).execute(&mut *tx).await?;
            r.profiles_created += 1;
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_names() {
        assert_eq!(split_name("CR-PLA @K2 Plus-all.json"), Some(("CR-PLA @K2 Plus".into(), "CR-PLA".into(), "K2 Plus".into())));
        assert_eq!(split_name("Generic PLA @K1C 0.6 nozzle.json").unwrap().2, "K1C 0.6 nozzle");
        assert_eq!(split_name("Generic PLA.json"), None);
        assert_eq!(split_name("x @Y.txt"), None);
    }

    #[test]
    fn takes_the_newest_version_and_maps_settings() {
        let doc = json!({"filament_type": "PLA", "filament_id": "OFp4ETDP", "settings": {
            "filament_vendor": {"2.4.0": ["Creality"]},
            "nozzle_temperature": {"2.4.0": ["220"], "2.10.0": ["225"], "2.5.0": ["222"]},
            "hot_plate_temp": {"2.4.0": ["55"]},
            "filament_max_volumetric_speed": {"2.4.0": ["16"], "2.5.0": ["18"]},
            "pressure_advance": {"2.4.0": "0.04"},
            "filament_density": {"2.4.0": ["1.24"]}}});
        let p = parse_filament(&doc).unwrap();
        assert_eq!((p.material_class.as_str(), p.brand.as_str()), ("PLA", "Creality"));
        assert_eq!(p.settings, json!({"nozzle_temp_c": 225.0, "bed_temp_c": 55.0, "max_volumetric_speed_mm3_s": 18.0, "pressure_advance": 0.04}));
        assert_eq!(p.specs, json!({"density_g_cm3": 1.24}));
        assert!(parse_filament(&json!({"settings": {}})).is_err());
    }

    #[test]
    fn rejects_unsafe_names() {
        assert!(clean("v", "Creality").is_ok() && clean("p", "K2 Plus").is_ok());
        for bad in ["", "../x", "a/b", "a?b", "a\\b"] { assert!(clean("v", bad).is_err(), "{bad}"); }
    }

    #[test]
    fn download_links_stay_on_known_hosts() {
        let api = reqwest::Url::parse("http://127.0.0.1:9000/repos").unwrap();
        let ok = |s: &str| allowed_download(&api, &reqwest::Url::parse(s).unwrap());
        assert!(ok("http://127.0.0.1:9000/raw/a.json") && ok("https://raw.githubusercontent.com/x/y.json"));
        assert!(!ok("http://127.0.0.1:9001/a.json") && !ok("http://169.254.169.254/latest") && !ok("https://evil.example/a.json"));
    }
}
