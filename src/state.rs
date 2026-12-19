use std::sync::Arc;

use sqlx::PgPool;
use tokio::sync::Mutex;
use tower_sessions_sqlx_store::PostgresStore;

use crate::config::Config;
use crate::jira::client::JiraClient;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub session_store: PostgresStore,
    pub jira: Option<JiraClient>,
    pub sync_lock: Arc<Mutex<()>>,
}
