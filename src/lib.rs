pub mod config;
pub mod error;
pub mod health;
pub mod state;

use axum::Router;
use axum::routing::get;

use crate::state::AppState;

pub fn build_app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health::health))
        .with_state(state)
}
