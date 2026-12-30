use stockroom::{adapters::AdapterManager, build_app, db, start_adapters, state::AppState};
use tracing_subscriber::EnvFilter;

fn env_bool(key: &str, default: bool) -> bool {
    std::env::var(key).map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on")).unwrap_or(default)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "stockroom=info,tower_http=info".into()))
        .init();

    let bind = std::env::var("STOCKROOM_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://./data/stockroom.db".into());
    if let Some(path) = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:")) {
        if let Some(dir) = std::path::Path::new(path.split('?').next().unwrap_or(path)).parent() {
            if !dir.as_os_str().is_empty() { std::fs::create_dir_all(dir)?; }
        }
    }

    let pool = db::connect(&url).await?;
    if env_bool("STOCKROOM_SEED_DEMO", true) { db::seed_demo(&pool).await?; }
    let state = AppState { db: pool, adapters: AdapterManager::new(), require_token: env_bool("STOCKROOM_REQUIRE_TOKEN", false) };
    start_adapters(&state).await?;
    stockroom::consumption::spawn(state.clone());

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!("stockroom listening on http://{bind} (api docs at /api/docs)");
    axum::serve(listener, build_app(state)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
