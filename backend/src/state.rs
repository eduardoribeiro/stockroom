use sqlx::SqlitePool;

use crate::adapters::AdapterManager;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub adapters: AdapterManager,
    /// When true, `/api/v1/*` (except health) requires `Authorization: Bearer <token>`.
    pub require_token: bool,
}

pub fn new_id() -> String { ulid::Ulid::new().to_string().to_lowercase() }
pub fn now() -> String { chrono::Utc::now().to_rfc3339() }
