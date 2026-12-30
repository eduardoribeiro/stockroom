use axum::{body::Body, http::{Request, StatusCode}, routing::get, Router};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use stockroom::{adapters::AdapterManager, build_app, db, state::AppState};
use tower::ServiceExt;

async fn app() -> Router {
    let pool = db::connect("sqlite::memory:").await.unwrap();
    build_app(AppState { db: pool, adapters: AdapterManager::new(), require_token: false })
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(uri).header("content-type", "application/json")
        .body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn bundle() -> Value {
    json!({
        "version": 2,
        "brands": [{"id": "creality", "name": "Creality"}, {"id": "esun", "name": "eSUN"}],
        "machines": [{
            "schema_version": 1, "id": "creality-k2-plus", "name": "K2 Plus", "brand_id": "creality", "tech_type": "fdm",
            "kinematics": "corexy", "enclosure": "full", "heated_chamber": {"active": true, "max_temp_c": 60},
            "build_volume_mm": {"x": 350, "y": 350, "z": 350}
        }],
        "materials": [
            {"id": "esun-pla-plus", "name": "PLA+", "brand_id": "esun", "tech_type": "fdm", "material_class": "PLA",
             "specs": {"diameter_mm": 1.75}, "variants": [{"id": "esun-pla-plus-black"}],
             "provenance": [{"source": "seed", "upstream_id": null, "license": "CC0-1.0", "last_synced": "2026-12-30"}]},
            {"id": "elegoo-resin", "name": "Resin", "brand_id": "esun", "tech_type": "sla", "material_class": "RESIN", "specs": {}, "variants": [], "provenance": []},
            {"id": "birch-ply", "name": "Birch ply", "brand_id": "esun", "tech_type": "laser", "material_class": "WOOD", "specs": {}, "variants": [], "provenance": []}
        ],
        "profiles": [
            {"id": "esun-pla-plus--creality-k2-plus", "name": "PLA+ on K2 Plus", "material_id": "esun-pla-plus", "machine_id": "creality-k2-plus", "environment": {}, "settings": {"nozzle_temp_c": 215}},
            {"id": "esun-pla-plus--enclosed-fdm", "name": "PLA+ enclosed", "material_id": "esun-pla-plus", "machine_match": {"tech_type": "fdm", "enclosure": ["full"]}, "environment": {}, "settings": {"nozzle_temp_c": 210}}
        ]
    })
}

async fn profiles(app: &Router) -> Vec<Value> { call(app, "GET", "/api/v1/profiles", None).await.1.as_array().unwrap().clone() }

#[tokio::test]
async fn import_links_and_is_idempotent() {
    let app = app().await;
    let (s, r) = call(&app, "POST", "/api/v1/registry/import", Some(bundle())).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!((r["materials_created"].as_u64(), r["profiles_created"].as_u64()), (Some(2), Some(1)));
    let skipped = r["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|x| x["id"] == "birch-ply" && x["reason"].as_str().unwrap().contains("laser")), "{r}");
    assert!(skipped.iter().any(|x| x["id"] == "esun-pla-plus--creality-k2-plus" && x["reason"].as_str().unwrap().contains("no machine is linked")), "{r}");

    let ps = profiles(&app).await;
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0]["source"], "registry");
    assert!(ps[0]["machine_id"].is_null() && ps[0]["machine_match"]["enclosure"][0] == "full");

    let (_, mats) = call(&app, "GET", "/api/v1/materials", None).await;
    let m = &mats.as_array().unwrap()[0];
    assert_eq!((m["brand"].as_str(), m["registry_id"].as_str()), (Some("eSUN"), Some("esun-pla-plus")));
    assert_eq!(m["provenance"][0]["license"], "CC0-1.0");
    assert_eq!(m["specs"]["variants"][0]["id"], "esun-pla-plus-black");

    // The picker lists only fdm models, with the brand name.
    let (_, st) = call(&app, "GET", "/api/v1/registry", None).await;
    assert_eq!(st["machines"], json!([{"id": "creality-k2-plus", "name": "K2 Plus", "brand": "Creality"}]));
    assert_eq!(st["snapshot"]["source"], "upload");

    // Creating a machine with a registry model copies its capabilities and attaches the model's profile.
    let (s, mach) = call(&app, "POST", "/api/v1/machines", Some(json!({"name": "My K2", "adapter_kind": "mock", "registry_id": "creality-k2-plus"}))).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(mach["capabilities"]["build_volume_mm"]["x"], 350);
    assert!(mach["capabilities"].get("id").is_none() && mach["capabilities"].get("name").is_none());
    let mid = mach["id"].as_str().unwrap().to_owned();
    let ps = profiles(&app).await;
    assert_eq!(ps.len(), 2);
    assert!(ps.iter().any(|p| p["machine_id"] == mid.as_str() && p["settings"]["nozzle_temp_c"] == 215));

    // Re-importing updates in place.
    let (_, r) = call(&app, "POST", "/api/v1/registry/import", Some(bundle())).await;
    assert_eq!((r["materials_created"].as_u64(), r["materials_updated"].as_u64(), r["profiles_created"].as_u64(), r["profiles_updated"].as_u64()), (Some(0), Some(2), Some(0), Some(2)));
    assert_eq!(profiles(&app).await.len(), 2);

    // A second machine on the same model gets its own copy; unlinking removes only that machine's.
    let (_, m2) = call(&app, "POST", "/api/v1/machines", Some(json!({"name": "Other K2", "adapter_kind": "mock"}))).await;
    let m2 = m2["id"].as_str().unwrap();
    let (s, _) = call(&app, "PATCH", &format!("/api/v1/machines/{m2}/registry"), Some(json!({"registry_id": "creality-k2-plus"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(profiles(&app).await.len(), 3);
    let (s, un) = call(&app, "PATCH", &format!("/api/v1/machines/{m2}/registry"), Some(json!({"registry_id": null}))).await;
    assert_eq!((s, un["registry_id"].is_null()), (StatusCode::OK, true));
    assert_eq!(profiles(&app).await.len(), 2);

    // Unknown model / unknown machine.
    let (s, _) = call(&app, "PATCH", &format!("/api/v1/machines/{m2}/registry"), Some(json!({"registry_id": "nope"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&app, "PATCH", "/api/v1/machines/nope/registry", Some(json!({"registry_id": null}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Profile matching uses the imported capability profile for a machine built from registry data.
    let mat = mats.as_array().unwrap()[0]["id"].as_str().unwrap();
    let (_, matches) = call(&app, "GET", &format!("/api/v1/profiles/match?machine_id={mid}&material_id={mat}"), None).await;
    assert_eq!(matches[0]["reason"], "machine-specific");
    assert_eq!(matches[1]["reason"], "capability match");
}

#[tokio::test]
async fn rejects_bad_bundles_and_unlinked_machines_need_a_snapshot() {
    let app = app().await;
    let (s, _) = call(&app, "POST", "/api/v1/registry/import", Some(json!({"version": 3}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&app, "POST", "/api/v1/registry/import", Some(json!({"version": 1, "materials": [{"name": "no id"}]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, m) = call(&app, "POST", "/api/v1/machines", Some(json!({"name": "M", "adapter_kind": "mock"}))).await;
    let (s, e) = call(&app, "PATCH", &format!("/api/v1/machines/{}/registry", m["id"].as_str().unwrap()), Some(json!({"registry_id": "creality-k2-plus"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("import the registry first"));
}

async fn serve(index_sha: String, fdm: String) -> String {
    let index = json!({"version": 1, "files": {"all.json": {"path": "all.json", "sha256": index_sha}}}).to_string();
    let router = Router::new().route("/v1/index.json", get(move || { let i = index.clone(); async move { i } })).route("/v1/all.json", get(move || { let f = fdm.clone(); async move { f } }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn sync_verifies_the_checksum() {
    let body = bundle().to_string();
    let good = hex::encode(Sha256::digest(body.as_bytes()));
    // fetch() is exercised directly (the URL env var is process-global, so the handler path is covered by one test only).
    let url = serve(good, body.clone()).await;
    let got = stockroom::registry::fetch(&url).await.unwrap();
    assert_eq!(got, body);

    let bad = serve("0".repeat(64), body).await;
    let err = stockroom::registry::fetch(&bad).await.unwrap_err().to_string();
    assert!(err.contains("checksum mismatch"), "{err}");

    let err = stockroom::registry::fetch("http://127.0.0.1:1/v1").await.unwrap_err().to_string();
    assert!(err.contains("index.json"), "{err}");

    // The sync endpoint end to end against a local registry.
    let body = bundle().to_string();
    let url = serve(hex::encode(Sha256::digest(body.as_bytes())), body).await;
    std::env::set_var("STOCKROOM_REGISTRY_URL", &url);
    let app = app().await;
    let (s, r) = call(&app, "POST", "/api/v1/registry/sync", None).await;
    assert_eq!((s, r["materials_created"].as_u64()), (StatusCode::OK, Some(2)), "{r}");
    let (_, st) = call(&app, "GET", "/api/v1/registry", None).await;
    assert_eq!(st["snapshot"]["source"], url.as_str());
    std::env::remove_var("STOCKROOM_REGISTRY_URL");
}
