mod common;

use axum::body::to_bytes;
use axum::http::StatusCode;
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn health_reports_applied_migrations(pool: PgPool) {
    let response = common::get(common::test_app(pool).await, "/health").await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(json["migrations"].as_i64().unwrap() >= 1);
    assert!(!json["db_time"].as_str().unwrap().is_empty());
}

#[sqlx::test(migrations = false)]
async fn health_is_unavailable_without_migrations_table(pool: PgPool) {
    let response = common::get(common::test_app(pool).await, "/health").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
