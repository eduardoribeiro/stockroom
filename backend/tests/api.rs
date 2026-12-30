use axum::{body::Body, http::{Request, StatusCode}, Router};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use stockroom::{adapters::{AdapterManager, CockpitEvent}, build_app, db, state::AppState};
use tower::ServiceExt;

async fn state(require_token: bool) -> AppState {
    let pool = db::connect("sqlite::memory:").await.unwrap();
    AppState { db: pool, adapters: AdapterManager::new(), require_token }
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json");
    if let Some(t) = token { req = req.header("authorization", format!("Bearer {t}")); }
    let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn migrations_and_profile_check_constraint() {
    let st = state(false).await;
    let app = build_app(st);
    let (s, mat) = call(&app, "POST", "/api/v1/materials", Some(json!({"material_class":"PLA","brand":"eSUN","name":"PLA+"})), None).await;
    assert_eq!(s, StatusCode::CREATED);
    let mid = mat["id"].as_str().unwrap();
    // neither target set / both set -> 400 from handler
    let bad = json!({"name":"p","material_id":mid,"settings":{}});
    assert_eq!(call(&app, "POST", "/api/v1/profiles", Some(bad), None).await.0, StatusCode::BAD_REQUEST);
    let ok = json!({"name":"p","material_id":mid,"machine_match":{"tech_type":"fdm"},"settings":{"nozzle_temp_c":210}});
    assert_eq!(call(&app, "POST", "/api/v1/profiles", Some(ok), None).await.0, StatusCode::CREATED);
    // the DB-level CHECK also rejects direct bad inserts
    let st2 = state(false).await;
    let r = sqlx::query("INSERT INTO profiles (id,tech_type,name,material_id,created_at,updated_at) VALUES ('x','fdm','n','m','t','t')").execute(&st2.db).await;
    assert!(r.is_err());
}

#[tokio::test]
async fn inventory_bays_job_check_and_matching() {
    let app = build_app(state(false).await);
    let (_, mat) = call(&app, "POST", "/api/v1/materials", Some(json!({"material_class":"PLA","brand":"eSUN","name":"PLA+"})), None).await;
    let mid = mat["id"].as_str().unwrap().to_owned();
    let (s, stock) = call(&app, "POST", "/api/v1/stock-items", Some(json!({"material_id":mid,"variant":{"color_hex":"#111111"},"initial_qty":1000,"remaining_qty":150})), None).await;
    assert_eq!(s, StatusCode::CREATED);
    let sid = stock["id"].as_str().unwrap().to_owned();
    let (s, m) = call(&app, "POST", "/api/v1/machines", Some(json!({"name":"K2","adapter_kind":"mock","capabilities":{"enclosure":"full","heated_chamber":{"active":true}}})), None).await;
    assert_eq!(s, StatusCode::CREATED);
    let machine = m["id"].as_str().unwrap().to_owned();
    assert_eq!(call(&app, "POST", "/api/v1/machines", Some(json!({"name":"x","adapter_kind":"nope"})), None).await.0, StatusCode::BAD_REQUEST);

    let (s, bay) = call(&app, "PUT", &format!("/api/v1/machines/{machine}/bays/0/0"), Some(json!({"stock_item_id": sid})), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(bay["state"], "loaded");

    let planned = json!([
        {"slot":[0,0],"material_class":"PLA","required_g":100},
        {"slot":[0,1],"material_class":"PLA","required_g":10},
    ]);
    let (_, job) = call(&app, "POST", "/api/v1/jobs", Some(json!({"machine_id":machine,"name":"j","planned_materials":planned})), None).await;
    let (s, check) = call(&app, "GET", &format!("/api/v1/jobs/{}/material-check", job["id"].as_str().unwrap()), None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(check[0]["status"], "ok");
    assert_eq!(check[1]["status"], "missing");

    // low stock
    call(&app, "PATCH", &format!("/api/v1/stock-items/{sid}"), Some(json!({"remaining_qty": 50})), None).await;
    let (_, check) = call(&app, "GET", &format!("/api/v1/jobs/{}/material-check", job["id"].as_str().unwrap()), None, None).await;
    assert_eq!(check[0]["status"], "low");

    // profile matching: machine-specific outranks capability match
    for body in [
        json!({"name":"generic","material_id":mid,"machine_match":{"enclosure":["full"]},"settings":{"nozzle_temp_c":210}}),
        json!({"name":"specific","material_id":mid,"machine_id":machine,"settings":{"nozzle_temp_c":215}}),
        json!({"name":"open-frame","material_id":mid,"machine_match":{"enclosure":["none"]},"settings":{"nozzle_temp_c":220}}),
    ] { assert_eq!(call(&app, "POST", "/api/v1/profiles", Some(body), None).await.0, StatusCode::CREATED); }
    let (_, ms) = call(&app, "GET", &format!("/api/v1/profiles/match?machine_id={machine}&material_id={mid}"), None, None).await;
    let names: Vec<_> = ms.as_array().unwrap().iter().map(|m| m["profile"]["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["specific", "generic"]);
}

#[tokio::test]
async fn token_auth() {
    let app = build_app(state(true).await);
    assert_eq!(call(&app, "GET", "/api/v1/health", None, None).await.0, StatusCode::OK);
    assert_eq!(call(&app, "GET", "/api/v1/materials", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, "GET", "/api/v1/materials", None, Some("sr_bad")).await.0, StatusCode::UNAUTHORIZED);

    // bootstrap: create a token directly, as the first one cannot be made through an authenticated API
    let st = state(true).await;
    let app = build_app(st.clone());
    let secret = "sr_testtoken";
    use sha2::{Digest, Sha256};
    sqlx::query("INSERT INTO api_tokens (id,name,prefix,token_hash,created_at) VALUES ('1','t','sr_testto',?,'now')")
        .bind(hex::encode(Sha256::digest(secret.as_bytes()))).execute(&st.db).await.unwrap();
    assert_eq!(call(&app, "GET", "/api/v1/materials", None, Some(secret)).await.0, StatusCode::OK);
    let (s, created) = call(&app, "POST", "/api/v1/tokens", Some(json!({"name":"ci"})), Some(secret)).await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(created["secret"].as_str().unwrap().starts_with("sr_"));
    let (_, list) = call(&app, "GET", "/api/v1/tokens", None, Some(secret)).await;
    assert!(list.to_string().find("token_hash").is_none(), "hash must never be returned");
}

#[tokio::test]
async fn mock_adapter_events_and_websocket() {
    let st = state(false).await;
    db::seed_demo(&st.db).await.unwrap();
    stockroom::start_adapters(&st).await.unwrap();

    // adapter emits normalized events on the broadcast channel
    let mut rx = st.adapters.sink.subscribe();
    let mut kinds = std::collections::HashSet::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    while kinds.len() < 4 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(ev)) = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await { kinds.insert(ev.kind()); }
    }
    assert!(kinds.is_superset(&["telemetry", "bay_state", "job_progress", "connection"].into()), "got {kinds:?}");

    // real websocket client against a bound server
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_app(st.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws/cockpit")).await.unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next()).await.unwrap().unwrap().unwrap();
    let ev: CockpitEvent = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert!(!ev.machine_id().is_empty());

    // filter by unknown machine yields nothing from the snapshot
    let (mut ws2, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws/cockpit?machine_id=nope")).await.unwrap();
    assert!(tokio::time::timeout(std::time::Duration::from_millis(1500), ws2.next()).await.is_err());
}

#[tokio::test]
async fn openapi_and_spa_fallback() {
    let app = build_app(state(false).await);
    let (s, doc) = call(&app, "GET", "/api/openapi.json", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(doc["paths"]["/api/v1/jobs/{id}/material-check"].is_object());
    assert!(doc["components"]["schemas"]["CockpitEvent"].is_object());
    // unknown /api path is a 404, not index.html
    assert_eq!(call(&app, "GET", "/api/v1/nope", None, None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bays_show_the_assigned_spool_and_a_spool_sits_in_one_slot_only() {
    let app = build_app(state(false).await);
    let (_, mat) = call(&app, "POST", "/api/v1/materials", Some(json!({"material_class":"PETG","brand":"eSUN","name":"PETG"})), None).await;
    let (_, stock) = call(&app, "POST", "/api/v1/stock-items", Some(json!({"material_id":mat["id"],"variant":{"color_hex":"#2F6FDE"},"initial_qty":1000,"remaining_qty":640})), None).await;
    let (_, m) = call(&app, "POST", "/api/v1/machines", Some(json!({"name":"K2","adapter_kind":"mock"})), None).await;
    let (mid, sid) = (m["id"].as_str().unwrap(), stock["id"].as_str().unwrap());

    call(&app, "PUT", &format!("/api/v1/machines/{mid}/bays/0/1"), Some(json!({"stock_item_id": sid})), None).await;
    let (_, bays) = call(&app, "GET", &format!("/api/v1/machines/{mid}/bays"), None, None).await;
    let a = &bays[0]["assigned"];
    assert_eq!((a["material_name"].as_str(), a["material_class"].as_str(), a["color_hex"].as_str(), a["remaining_qty"].as_f64()), (Some("eSUN PETG"), Some("PETG"), Some("#2F6FDE"), Some(640.0)));

    // moving the spool to slot 3 unloads slot 1
    call(&app, "PUT", &format!("/api/v1/machines/{mid}/bays/0/3"), Some(json!({"stock_item_id": sid})), None).await;
    let (_, bays) = call(&app, "GET", &format!("/api/v1/machines/{mid}/bays"), None, None).await;
    let by_slot = |s: i64| bays.as_array().unwrap().iter().find(|b| b["slot_index"] == s).unwrap().clone();
    assert!(by_slot(1)["assigned"].is_null() && by_slot(1)["state"] == "empty");
    assert_eq!(by_slot(3)["assigned"]["stock_item_id"], sid);
    // unloading
    call(&app, "PUT", &format!("/api/v1/machines/{mid}/bays/0/3"), Some(json!({"stock_item_id": null})), None).await;
    let (_, bays) = call(&app, "GET", &format!("/api/v1/machines/{mid}/bays"), None, None).await;
    assert!(bays.as_array().unwrap().iter().all(|b| b["assigned"].is_null()));
}
