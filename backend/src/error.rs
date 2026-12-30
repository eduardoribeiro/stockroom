use axum::{http::StatusCode, response::{IntoResponse, Response}, Json};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("database error")]
    Db(#[from] sqlx::Error),
}

pub type AppResult<T> = Result<T, AppError>;

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            AppError::NotFound => (StatusCode::NOT_FOUND, self.to_string()),
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.clone()),
            AppError::Conflict(m) => (StatusCode::CONFLICT, m.clone()),
            AppError::Unavailable(m) => (StatusCode::BAD_GATEWAY, m.clone()),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, self.to_string()),
            AppError::Db(sqlx::Error::RowNotFound) => (StatusCode::NOT_FOUND, "not found".into()),
            AppError::Db(sqlx::Error::Database(d)) if d.is_unique_violation() || d.is_foreign_key_violation() || d.is_check_violation() =>
                (StatusCode::CONFLICT, d.message().to_owned()),
            AppError::Db(e) => { tracing::error!("db error: {e}"); (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into()) }
        };
        (status, Json(json!({ "error": msg }))).into_response()
    }
}
