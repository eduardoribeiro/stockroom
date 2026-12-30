pub mod adapters;
pub mod api;
pub mod consumption;
pub mod db;
pub mod domain;
pub mod embed;
pub mod error;
pub mod models;
pub mod openapi;
pub mod registry;
pub mod slicer_profiles;
pub mod state;
pub mod ws;

use axum::{routing::get, Router};
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::{adapters::AdapterManager, state::AppState};

pub fn build_app(state: AppState) -> Router {
    Router::new()
        .nest("/api/v1", api::router(state.clone()))
        .route("/ws/cockpit", get(ws::cockpit))
        .merge(SwaggerUi::new("/api/docs").url("/api/openapi.json", openapi::ApiDoc::openapi()))
        .fallback(embed::serve)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Start adapters for every machine already in the database.
pub async fn start_adapters(state: &AppState) -> anyhow::Result<()> {
    let machines: Vec<models::Machine> = sqlx::query_as("SELECT * FROM machines").fetch_all(&state.db).await?;
    for m in machines {
        match AdapterManager::build(&m.adapter_kind, &m.connection) {
            Some(a) => state.adapters.start(m.id, a),
            None => tracing::warn!(machine = %m.id, kind = %m.adapter_kind, "no adapter for machine"),
        }
    }
    Ok(())
}
