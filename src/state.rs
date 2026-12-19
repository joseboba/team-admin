use std::sync::Arc;

use sqlx::PgPool;
use tower_sessions_sqlx_store::PostgresStore;

use crate::config::Config;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub session_store: PostgresStore,
}
