use std::sync::Arc;
use std::time::Duration;

use portal_equipo::auth;
use portal_equipo::build_app;
use portal_equipo::config::Config;
use portal_equipo::jira::{self, client::JiraClient};
use portal_equipo::state::AppState;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tokio::signal;
use tokio::sync::Mutex;
use tower_sessions_sqlx_store::PostgresStore;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    run().await
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,portal_equipo=info")),
        )
        .init();

    let config = Config::from_env()?;

    let timezone = config.timezone.clone();
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(30))
        .after_connect(move |connection, _| {
            let timezone = timezone.clone();
            Box::pin(async move {
                sqlx::query("select set_config('TimeZone', $1, false)")
                    .bind(timezone)
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect(&config.database_url)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;

    let session_store = PostgresStore::new(pool.clone());
    session_store.migrate().await?;

    auth::bootstrap_tl(&pool, &config)
        .await
        .map_err(|error| format!("bootstrap failed: {error:?}"))?;
    auth::decoy_hash();

    jira::mark_interrupted_runs(&pool).await?;
    let jira_client = config
        .jira
        .as_ref()
        .map(|settings| JiraClient::new(&settings.base_url, &settings.email, &settings.api_token))
        .transpose()
        .map_err(|error| format!("jira client failed: {error}"))?;

    let port = config.port;
    let state = AppState {
        pool,
        config: Arc::new(config),
        session_store,
        jira: jira_client,
        sync_lock: Arc::new(Mutex::new(())),
    };
    jira::spawn_scheduler(state.clone());
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, "listening");
    axum::serve(listener, build_app(state))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
    };
    let terminate = async {
        if let Ok(mut stream) = signal::unix::signal(signal::unix::SignalKind::terminate()) {
            stream.recv().await;
        }
    };
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
