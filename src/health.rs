use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;

use crate::state::AppState;

#[derive(Serialize)]
pub struct Health {
    db_time: String,
    migrations: i64,
}

pub async fn health(State(state): State<AppState>) -> Result<Json<Health>, StatusCode> {
    let (db_time, migrations): (String, i64) =
        sqlx::query_as("select now()::text, (select count(*) from _sqlx_migrations where success)")
            .fetch_one(&state.pool)
            .await
            .map_err(|error| {
                tracing::error!(%error, "health check failed");
                StatusCode::SERVICE_UNAVAILABLE
            })?;
    Ok(Json(Health {
        db_time,
        migrations,
    }))
}
