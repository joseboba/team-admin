pub mod client;
pub mod mapping;

use std::time::Duration;

use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::State;
use axum::response::Redirect;
use serde::Deserialize;
use sqlx::{FromRow, PgConnection, PgPool};
use time::Date;
use tokio::time::{MissedTickBehavior, interval};
use tower_sessions::session_store::ExpiredDeletion;

use crate::auth::{Auth, Nav, TlOnly};
use crate::calendar::Dates;
use crate::deliverables::{self, ChangeSource, DateField, Reason};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

use client::{JiraClient, JiraError};
use mapping::{Issue, IssueRecord, StatusConfig, delivered_at, map_issue};

const MAX_PAGES: usize = 20;
const MAX_CHANGELOG_PAGES: usize = 10;
const MAX_ERROR_CHARS: usize = 1000;
const MAX_TITLE_CHARS: usize = 300;
const RECENT_RUNS: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Schedule,
    Manual,
    Login,
}

impl Trigger {
    fn as_str(self) -> &'static str {
        match self {
            Trigger::Schedule => "schedule",
            Trigger::Manual => "manual",
            Trigger::Login => "login",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    Completed { read: i32, changed: i32 },
    Failed(String),
    AlreadyRunning,
    Disabled,
}

#[derive(FromRow)]
struct ConfigRecord {
    jql: String,
    enabled: bool,
    review_statuses: Vec<String>,
    delivered_statuses: Vec<String>,
    cancelled_statuses: Vec<String>,
}

impl ConfigRecord {
    fn statuses(&self) -> StatusConfig {
        StatusConfig {
            review: self.review_statuses.clone(),
            delivered: self.delivered_statuses.clone(),
            cancelled: self.cancelled_statuses.clone(),
        }
    }

    fn ready(&self) -> bool {
        self.enabled && !self.jql.trim().is_empty()
    }
}

#[derive(FromRow)]
struct Previous {
    jira_due_date: Option<Date>,
    delivered_on: Option<Date>,
}

#[derive(Default)]
struct Counters {
    read: i32,
    changed: i32,
}

fn describe(error: AppError) -> String {
    match error {
        AppError::Validation(message)
        | AppError::Conflict(message)
        | AppError::Internal(message) => message,
        AppError::NotFound => "registro no encontrado".to_string(),
        AppError::Forbidden | AppError::Unauthenticated => "sin permiso".to_string(),
    }
}

fn database(error: sqlx::Error) -> String {
    error.to_string()
}

pub async fn mark_interrupted_runs(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "update jira_sync_runs set finished_at = now(), error = 'interrupted'
         where finished_at is null",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn load_config(pool: &PgPool) -> Result<ConfigRecord, sqlx::Error> {
    sqlx::query_as(
        "select jql, enabled, review_statuses, delivered_statuses, cancelled_statuses
         from jira_config",
    )
    .fetch_one(pool)
    .await
}

pub async fn run_sync(state: &AppState, trigger: Trigger) -> SyncOutcome {
    let Ok(_guard) = state.sync_lock.try_lock() else {
        return SyncOutcome::AlreadyRunning;
    };
    execute(state, trigger).await
}

pub fn spawn_sync(state: AppState, trigger: Trigger) -> bool {
    let Ok(guard) = state.sync_lock.clone().try_lock_owned() else {
        return false;
    };
    tokio::spawn(async move {
        let _guard = guard;
        if let SyncOutcome::Failed(error) = execute(&state, trigger).await {
            tracing::warn!(%error, "jira sync failed");
        }
    });
    true
}

pub fn spawn_scheduler(state: AppState) {
    let minutes = state.config.jira_sync_interval_minutes;
    tokio::spawn(async move {
        let mut ticker = interval(Duration::from_secs(minutes * 60));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if let Err(error) = state.session_store.delete_expired().await {
                tracing::warn!(%error, "expired sessions cleanup failed");
            }
            if let SyncOutcome::Failed(error) = run_sync(&state, Trigger::Schedule).await {
                tracing::warn!(%error, "jira sync failed");
            }
        }
    });
}

async fn execute(state: &AppState, trigger: Trigger) -> SyncOutcome {
    let config = match load_config(&state.pool).await {
        Ok(config) => config,
        Err(error) => return SyncOutcome::Failed(error.to_string()),
    };
    let Some(client) = state.jira.as_ref().filter(|_| config.ready()) else {
        return SyncOutcome::Disabled;
    };
    let run_id: i64 =
        match sqlx::query_scalar("insert into jira_sync_runs (trigger) values ($1) returning id")
            .bind(trigger.as_str())
            .fetch_one(&state.pool)
            .await
        {
            Ok(id) => id,
            Err(error) => return SyncOutcome::Failed(error.to_string()),
        };
    let mut counters = Counters::default();
    let result = sync_pages(state, client, &config, &mut counters).await;
    let error = result
        .as_ref()
        .err()
        .map(|message| message.chars().take(MAX_ERROR_CHARS).collect::<String>());
    let finished = sqlx::query(
        "update jira_sync_runs
         set finished_at = now(), issues_read = $2, issues_changed = $3, error = $4
         where id = $1",
    )
    .bind(run_id)
    .bind(counters.read)
    .bind(counters.changed)
    .bind(error)
    .execute(&state.pool)
    .await;
    match (result, finished) {
        (Err(message), _) => SyncOutcome::Failed(message),
        (Ok(()), Err(error)) => SyncOutcome::Failed(error.to_string()),
        (Ok(()), Ok(_)) => SyncOutcome::Completed {
            read: counters.read,
            changed: counters.changed,
        },
    }
}

async fn sync_pages(
    state: &AppState,
    client: &JiraClient,
    config: &ConfigRecord,
    counters: &mut Counters,
) -> Result<(), String> {
    let statuses = config.statuses();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page = client
            .search_page(&config.jql, token.as_deref())
            .await
            .map_err(|error| error.to_string())?;
        for issue in &page.issues {
            counters.read += 1;
            if process_issue(state, client, &statuses, issue).await? {
                counters.changed += 1;
            }
        }
        token = page.next_page_token;
        if token.is_none() || page.is_last == Some(true) {
            return Ok(());
        }
    }
    Err(JiraError::TooManyIssues.to_string())
}

async fn delivered_timestamp(
    client: &JiraClient,
    record: &IssueRecord,
    statuses: &StatusConfig,
) -> Result<Option<String>, JiraError> {
    for page_number in 0..MAX_CHANGELOG_PAGES {
        let page = client.changelog(&record.key, page_number * 100).await?;
        if let Some(created) = delivered_at(&page.values, statuses, &record.jira_status) {
            return Ok(Some(created));
        }
        if page.is_last != Some(false) || page.values.is_empty() {
            break;
        }
    }
    Ok(record.resolution.clone())
}

async fn process_issue(
    state: &AppState,
    client: &JiraClient,
    statuses: &StatusConfig,
    issue: &Issue,
) -> Result<bool, String> {
    if !forms::is_issue_key(&issue.key) {
        tracing::warn!(key = %issue.key, "skipping issue with an unexpected key");
        return Ok(false);
    }
    let record = map_issue(issue, statuses);
    let previous: Option<Previous> =
        sqlx::query_as("select jira_due_date, delivered_on from deliverables where jira_key = $1")
            .bind(&record.key)
            .fetch_optional(&state.pool)
            .await
            .map_err(database)?;
    let needs_delivery_date = record.status == "delivered"
        && previous
            .as_ref()
            .is_none_or(|previous| previous.delivered_on.is_none());
    let delivered = if needs_delivery_date {
        delivered_timestamp(client, &record, statuses)
            .await
            .map_err(|error| error.to_string())?
    } else {
        None
    };

    let mut tx = state.pool.begin().await.map_err(database)?;
    let release_id = match &record.version {
        Some(version) => Some(
            sqlx::query_scalar::<_, i64>(
                "insert into releases (name, jira_version_id, target_date, released_at)
                 values ($1, $2, $3, $4)
                 on conflict (jira_version_id) do update
                 set name = excluded.name, target_date = excluded.target_date,
                     released_at = excluded.released_at
                 returning id",
            )
            .bind(&version.name)
            .bind(&version.id)
            .bind(version.target_date)
            .bind(version.released_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(database)?,
        ),
        None => None,
    };
    let title: String = match record
        .title
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
    {
        title if title.trim().is_empty() => record.key.clone(),
        title => title,
    };
    let changed_id: Option<i64> = sqlx::query_scalar(
        "insert into deliverables
            (title, jira_key, jira_status, jira_due_date, jira_parent_key, owner_id, release_id,
             status, delivered_on, jira_synced_at)
         values ($1, $2, $3, $4, $5, (select id from users where jira_account_id = $6), $7, $8,
             case when $8 = 'delivered' then coalesce($9::text::timestamptz::date, current_date) end,
             now())
         on conflict (jira_key) do update set
            title = excluded.title,
            jira_status = excluded.jira_status,
            jira_due_date = excluded.jira_due_date,
            jira_parent_key = excluded.jira_parent_key,
            owner_id = excluded.owner_id,
            release_id = coalesce(excluded.release_id, deliverables.release_id),
            status = excluded.status,
            delivered_on = case when excluded.status = 'delivered'
                then coalesce(deliverables.delivered_on, excluded.delivered_on) end,
            jira_synced_at = now()
         where (deliverables.title, deliverables.jira_status, deliverables.jira_due_date,
                deliverables.jira_parent_key, deliverables.owner_id, deliverables.release_id,
                deliverables.status, deliverables.delivered_on)
            is distinct from
               (excluded.title, excluded.jira_status, excluded.jira_due_date,
                excluded.jira_parent_key, excluded.owner_id,
                coalesce(excluded.release_id, deliverables.release_id), excluded.status,
                case when excluded.status = 'delivered'
                    then coalesce(deliverables.delivered_on, excluded.delivered_on) end)
         returning id",
    )
    .bind(title)
    .bind(&record.key)
    .bind(&record.jira_status)
    .bind(record.due_date)
    .bind(&record.parent_key)
    .bind(&record.account_id)
    .bind(release_id)
    .bind(record.status)
    .bind(delivered)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?;

    if let (Some(id), Some(due)) = (changed_id, record.due_date) {
        let due_changed = previous
            .as_ref()
            .is_none_or(|previous| previous.jira_due_date != Some(due));
        if due_changed {
            apply_due_date(&mut tx, id, due).await?;
        }
    }
    tx.commit().await.map_err(database)?;
    Ok(changed_id.is_some())
}

async fn apply_due_date(conn: &mut PgConnection, id: i64, due: Date) -> Result<(), String> {
    let committed: Option<Date> =
        sqlx::query_scalar("select committed_date from deliverables where id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .map_err(database)?;
    match committed {
        None => {
            deliverables::apply_date_change(
                conn,
                id,
                DateField::Committed,
                due,
                Reason::Initial,
                ChangeSource::Jira,
                None,
            )
            .await
            .map_err(describe)?;
        }
        Some(committed) if committed != due => {
            sqlx::query(
                "insert into date_change_requests (deliverable_id, field, old_date, new_date, source)
                 values ($1, 'committed', $2, $3, 'jira')
                 on conflict (deliverable_id, field, source) where status = 'pending'
                 do update set old_date = excluded.old_date, new_date = excluded.new_date",
            )
            .bind(id)
            .bind(committed)
            .bind(due)
            .execute(&mut *conn)
            .await
            .map_err(database)?;
        }
        Some(_) => {
            sqlx::query(
                "delete from date_change_requests
                 where deliverable_id = $1 and source = 'jira' and status = 'pending'",
            )
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(database)?;
        }
    }
    Ok(())
}

pub async fn sync_ready(state: &AppState) -> Result<bool, AppError> {
    if state.jira.is_none() {
        return Ok(false);
    }
    Ok(load_config(&state.pool).await?.ready())
}

pub async fn sync_is_stale(pool: &PgPool, minutes: u64) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar(
        "select coalesce(max(started_at) < now() - make_interval(mins => $1), true)
         from jira_sync_runs",
    )
    .bind(i32::try_from(minutes).unwrap_or(i32::MAX))
    .fetch_one(pool)
    .await?)
}

pub struct RunRow {
    pub when: String,
    pub trigger_label: &'static str,
    pub read: i32,
    pub changed: i32,
    pub finished: bool,
    pub error: Option<String>,
}

pub struct SyncStatus {
    pub running: bool,
    pub last: Option<RunRow>,
}

pub struct Message {
    tone: &'static str,
    text: String,
}

#[derive(FromRow)]
struct RunRecord {
    started_on: Date,
    started_time: String,
    trigger: String,
    finished: bool,
    issues_read: i32,
    issues_changed: i32,
    error: Option<String>,
}

#[derive(Template, WebTemplate)]
#[template(path = "jira/index.html")]
pub struct JiraPage {
    nav: Option<Nav>,
    configured: bool,
    enabled: bool,
    jql: String,
    review: String,
    delivered: String,
    cancelled: String,
    interval_minutes: u64,
    message: Option<Message>,
    status: SyncStatus,
    runs: Vec<RunRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "jira/_status.html")]
pub struct StatusFragment {
    status: SyncStatus,
}

#[derive(Deserialize)]
pub struct ConfigForm {
    jql: String,
    enabled: bool,
    #[serde(default)]
    review_statuses: String,
    #[serde(default)]
    delivered_statuses: String,
    #[serde(default)]
    cancelled_statuses: String,
}

fn status_names(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn trigger_label(trigger: &str) -> &'static str {
    match trigger {
        "schedule" => "Programada",
        "manual" => "Manual",
        _ => "Al ingresar",
    }
}

async fn recent_runs(pool: &PgPool, limit: i64) -> Result<Vec<RunRow>, AppError> {
    let dates = Dates::load(pool).await?;
    let records: Vec<RunRecord> = sqlx::query_as(
        "select started_at::date as started_on, to_char(started_at, 'HH24:MI') as started_time,
            trigger, finished_at is not null as finished, issues_read, issues_changed, error
         from jira_sync_runs order by started_at desc, id desc limit $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(records
        .into_iter()
        .map(|record| RunRow {
            when: format!("{} · {}", dates.day(record.started_on), record.started_time),
            trigger_label: trigger_label(&record.trigger),
            read: record.issues_read,
            changed: record.issues_changed,
            finished: record.finished,
            error: record.error.map(|error| {
                if error == "interrupted" {
                    "Interrumpida".to_string()
                } else {
                    error
                }
            }),
        })
        .collect())
}

pub async fn sync_status(state: &AppState) -> Result<SyncStatus, AppError> {
    let running = state.sync_lock.try_lock().is_err();
    let last = recent_runs(&state.pool, 1).await?.into_iter().next();
    Ok(SyncStatus { running, last })
}

async fn page(
    state: &AppState,
    nav: Option<Nav>,
    message: Option<Message>,
) -> Result<JiraPage, AppError> {
    let config = load_config(&state.pool).await?;
    Ok(JiraPage {
        nav,
        configured: state.jira.is_some(),
        enabled: config.enabled,
        review: config.review_statuses.join(", "),
        delivered: config.delivered_statuses.join(", "),
        cancelled: config.cancelled_statuses.join(", "),
        jql: config.jql,
        interval_minutes: state.config.jira_sync_interval_minutes,
        message,
        status: sync_status(state).await?,
        runs: recent_runs(&state.pool, RECENT_RUNS).await?,
    })
}

pub async fn index(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<JiraPage, AppError> {
    page(&state, user.nav(), None).await
}

pub async fn save_config(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Form(form): Form<ConfigForm>,
) -> Result<Redirect, AppError> {
    sqlx::query(
        "update jira_config
         set jql = $1, enabled = $2, review_statuses = $3, delivered_statuses = $4,
             cancelled_statuses = $5, updated_by = $6, updated_at = now()",
    )
    .bind(form.jql.trim())
    .bind(form.enabled)
    .bind(status_names(&form.review_statuses))
    .bind(status_names(&form.delivered_statuses))
    .bind(status_names(&form.cancelled_statuses))
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/jira"))
}

pub async fn test_connection(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<JiraPage, AppError> {
    let message = match &state.jira {
        None => Message {
            tone: "error",
            text: "Jira no está configurado en el servicio.".to_string(),
        },
        Some(client) => match client.myself().await {
            Ok(name) => Message {
                tone: "success",
                text: format!("Conexión correcta como {name}."),
            },
            Err(error) => Message {
                tone: "error",
                text: format!("La conexión falló: {error}."),
            },
        },
    };
    page(&state, user.nav(), Some(message)).await
}

pub async fn start_sync(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
) -> Result<StatusFragment, AppError> {
    if state.jira.is_none() {
        return Err(AppError::Conflict(
            "Jira no está configurado en el servicio".to_string(),
        ));
    }
    if !sync_ready(&state).await? {
        return Err(AppError::Validation(
            "Activa la sincronización y define la JQL antes de sincronizar".to_string(),
        ));
    }
    spawn_sync(state.clone(), Trigger::Manual);
    Ok(StatusFragment {
        status: sync_status(&state).await?,
    })
}

pub async fn status(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
) -> Result<StatusFragment, AppError> {
    Ok(StatusFragment {
        status: sync_status(&state).await?,
    })
}
