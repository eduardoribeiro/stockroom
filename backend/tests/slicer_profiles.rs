use axum::{body::Body, extract::Path, http::{Request, StatusCode}, routing::get, Json, Router};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use stockroom::{adapters::AdapterManager, build_app, db, state::AppState};
use tower::ServiceExt;

async fn app() -> Router {
    build_app(AppState { db: db::connect("sqlite::memory:").await.unwrap(), adapters: AdapterManager::new(), require_token: false })
}
async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(uri).header("content-type", "application/json")
        .body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn filament(class: &str, nozzle: &str, bed: &str) -> Value {
    json!({"slicer": "orcaslicer", "vendor": "Creality", "filament_type": class, "filament_id": "OF123", "settings": {
        "filament_vendor": {"2.4.0": ["Creality"]},
        "nozzle_temperature": {"2.4.0": ["200"], "2.5.0": [nozzle]},
        "hot_plate_temp": {"2.4.0": [bed]}, "fan_max_speed": {"2.4.0": ["100"]},
        "filament_diameter": {"2.4.0": ["1.75"]}, "filament_density": {"2.4.0": ["1.24"]}}})
}

/// A fake GitHub API + raw host.
async fn serve() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let b2 = base.clone();
    let listing = move || { let b = b2.clone(); async move {
        let e = |n: &str| json!({"name": n, "type": "file", "download_url": format!("{b}/raw/{}", n.replace(' ', "%20"))});
        Json(json!([
            e("CR-PLA @K2 Plus-all.json"), e("CR-PETG @K2 Plus-all.json"), e("CR-PLA @K2 Pro-all.json"), e("CR-Broken @K2 Plus-all.json"),
            e("README.md"), e("Generic PLA.json"),
            // a link pointing somewhere else must never be fetched
            {"name": "CR-ABS @K2 Plus-all.json", "type": "file", "download_url": "http://169.254.169.254/latest/meta-data"},
        ]))
    } };
    let router = Router::new()
        .route("/repos/SimplyPrint/slicer-profiles-db/contents/profiles/orcaslicer/Creality/filament", get(listing))
        .route("/raw/{name}", get(|Path(n): Path<String>| async move {
            match n.as_str() {
                "CR-PLA @K2 Plus-all.json" => Json(filament("PLA", "225", "55")).into_response_(),
                "CR-PETG @K2 Plus-all.json" => Json(filament("PETG", "250", "70")).into_response_(),
                "CR-Broken @K2 Plus-all.json" => Json(json!({"settings": {}})).into_response_(),
                _ => (StatusCode::NOT_FOUND, "no").into_response_(),
            }
        }));
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    base
}
trait Resp { fn into_response_(self) -> axum::response::Response; }
impl<T: axum::response::IntoResponse> Resp for T { fn into_response_(self) -> axum::response::Response { self.into_response() } }

#[tokio::test]
async fn searches_imports_and_reimports_orca_profiles() {
    std::env::set_var("STOCKROOM_SLICER_PROFILES_API", serve().await);
    let app = app().await;
    let (_, m) = call(&app, "POST", "/api/v1/machines", Some(json!({"name": "My K2 Plus", "adapter_kind": "mock"}))).await;
    let mid = m["id"].as_str().unwrap();

    // search matches the printer exactly (K2 Plus, not K2 Pro), skips non-profiles and off-host links
    let (s, found) = call(&app, "POST", "/api/v1/slicer-profiles/search", Some(json!({"vendor": "Creality", "printer": "k2 plus"}))).await;
    assert_eq!(s, StatusCode::OK, "{found}");
    let names: Vec<&str> = found.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["CR-Broken @K2 Plus", "CR-PETG @K2 Plus", "CR-PLA @K2 Plus"], "{found}");

    let body = json!({"machine_id": mid, "vendor": "Creality", "printer": "K2 Plus"});
    let (s, r) = call(&app, "POST", "/api/v1/slicer-profiles/import", Some(body.clone())).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!((r["materials_created"].as_u64(), r["profiles_created"].as_u64()), (Some(2), Some(2)), "{r}");
    assert_eq!(r["skipped"][0]["id"], "CR-Broken @K2 Plus");

    let (_, ps) = call(&app, "GET", "/api/v1/profiles", None).await;
    let pla = ps.as_array().unwrap().iter().find(|p| p["name"] == "CR-PLA @K2 Plus").unwrap();
    assert_eq!((pla["machine_id"].as_str(), pla["source"].as_str()), (Some(mid), Some("registry")));
    assert_eq!(pla["settings"], json!({"nozzle_temp_c": 225.0, "bed_temp_c": 55.0, "part_fan_pct": 100.0}));
    let (_, mats) = call(&app, "GET", "/api/v1/materials", None).await;
    let m = mats.as_array().unwrap().iter().find(|m| m["name"] == "CR-PLA").unwrap();
    assert_eq!((m["material_class"].as_str(), m["brand"].as_str()), (Some("PLA"), Some("Creality")));
    assert!(m["provenance"]["license"].as_str().unwrap().contains("AGPL-3.0"));
    assert_eq!(m["specs"]["density_g_cm3"], 1.24);

    // importing again updates in place; a file selection narrows it
    let (_, r) = call(&app, "POST", "/api/v1/slicer-profiles/import", Some(json!({"machine_id": mid, "vendor": "Creality", "printer": "K2 Plus", "files": ["CR-PLA @K2 Plus-all.json"]}))).await;
    assert_eq!((r["profiles_created"].as_u64(), r["profiles_updated"].as_u64(), r["materials_updated"].as_u64()), (Some(0), Some(1), Some(1)), "{r}");
    assert_eq!(call(&app, "GET", "/api/v1/profiles", None).await.1.as_array().unwrap().len(), 2);

    // changing the machine's registry link must not wipe slicer-sourced profiles
    let (s, _) = call(&app, "PATCH", &format!("/api/v1/machines/{mid}/registry"), Some(json!({"registry_id": null}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(call(&app, "GET", "/api/v1/profiles", None).await.1.as_array().unwrap().len(), 2);

    // validation
    for (vendor, printer, want) in [("../etc", "K2 Plus", StatusCode::BAD_REQUEST), ("Creality", "a/b", StatusCode::BAD_REQUEST), ("Nope", "K2 Plus", StatusCode::BAD_REQUEST)] {
        let (s, e) = call(&app, "POST", "/api/v1/slicer-profiles/search", Some(json!({"vendor": vendor, "printer": printer}))).await;
        assert_eq!(s, want, "{vendor}/{printer}: {e}");
    }
    let (s, _) = call(&app, "POST", "/api/v1/slicer-profiles/import", Some(json!({"machine_id": "nope", "vendor": "Creality", "printer": "K2 Plus"}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "POST", "/api/v1/slicer-profiles/import", Some(json!({"machine_id": mid, "vendor": "Creality", "printer": "Nothing Here"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}
