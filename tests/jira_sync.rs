mod common;

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use common::{PASSWORD, body_text, get_as, login, post_form, test_state_with};
use portal_equipo::build_app;
use portal_equipo::jira::client::JiraClient;
use portal_equipo::jira::{self, SyncOutcome, Trigger};
use portal_equipo::state::AppState;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;

struct MockState {
    pages: Mutex<Vec<Value>>,
    failure: Mutex<Option<StatusCode>>,
    rate_limit_once: AtomicBool,
    searches: AtomicUsize,
    changelogs: AtomicUsize,
    unauthorized_requests: AtomicUsize,
}

struct Mock {
    url: String,
    state: Arc<MockState>,
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

async fn search(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, [(&'static str, &'static str); 1])> {
    let has_basic = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("Basic "));
    if !has_basic {
        state.unauthorized_requests.fetch_add(1, Ordering::SeqCst);
    }
    state.searches.fetch_add(1, Ordering::SeqCst);
    if let Some(status) = *state.failure.lock().unwrap() {
        return Err((status, [("content-type", "text/plain")]));
    }
    if state.rate_limit_once.swap(false, Ordering::SeqCst) {
        return Err((StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")]));
    }
    let index = usize::from(body["nextPageToken"].is_string());
    Ok(Json(state.pages.lock().unwrap()[index].clone()))
}

async fn changelog(State(state): State<Arc<MockState>>, Path(key): Path<String>) -> Json<Value> {
    state.changelogs.fetch_add(1, Ordering::SeqCst);
    if key == "DEV-3" {
        Json(fixture(include_str!("fixtures/jira/changelog_DEV-3.json")))
    } else {
        Json(json!({"values": [], "isLast": true}))
    }
}

async fn myself() -> Json<Value> {
    Json(json!({"displayName": "Cuenta de Prueba"}))
}

async fn start_mock() -> Mock {
    let state = Arc::new(MockState {
        pages: Mutex::new(vec![
            fixture(include_str!("fixtures/jira/search_page1.json")),
            fixture(include_str!("fixtures/jira/search_page2.json")),
        ]),
        failure: Mutex::new(None),
        rate_limit_once: AtomicBool::new(false),
        searches: AtomicUsize::new(0),
        changelogs: AtomicUsize::new(0),
        unauthorized_requests: AtomicUsize::new(0),
    });
    let router = Router::new()
        .route("/rest/api/3/search/jql", post(search))
        .route("/rest/api/3/issue/{key}/changelog", get(changelog))
        .route("/rest/api/3/myself", get(myself))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    Mock { url, state }
}

impl Mock {
    fn set_duedate(&self, key: &str, due: &str) {
        for page in self.state.pages.lock().unwrap().iter_mut() {
            for issue in page["issues"].as_array_mut().unwrap() {
                if issue["key"] == key {
                    issue["fields"]["duedate"] = json!(due);
                }
            }
        }
    }

    fn fail_with(&self, status: Option<StatusCode>) {
        *self.state.failure.lock().unwrap() = status;
    }
}

async fn state_for(pool: &PgPool, mock: &Mock) -> AppState {
    let client = JiraClient::new(&mock.url, "bot@test.local", "secret-token").unwrap();
    test_state_with(pool.clone(), Some(client)).await
}

async fn configure(pool: &PgPool) {
    sqlx::query(
        "update jira_config set enabled = true, jql = 'project = DEV',
            review_statuses = '{Code Review}', delivered_statuses = '{Listo para QA}',
            cancelled_statuses = '{Descartado}'",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn text_of(pool: &PgPool, sql: &'static str, key: &str) -> Option<String> {
    sqlx::query_scalar(sql)
        .bind(key)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn sync(state: &AppState) -> SyncOutcome {
    jira::run_sync(state, Trigger::Manual).await
}

#[sqlx::test(migrations = "./migrations")]
async fn reads_every_page_and_registers_the_run(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;

    assert_eq!(
        sync(&state).await,
        SyncOutcome::Completed {
            read: 5,
            changed: 5
        }
    );
    assert_eq!(mock.state.searches.load(Ordering::SeqCst), 2);
    assert_eq!(mock.state.unauthorized_requests.load(Ordering::SeqCst), 0);
    let run: (String, i32, i32, Option<String>, bool) = sqlx::query_as(
        "select trigger, issues_read, issues_changed, error, finished_at is not null from jira_sync_runs",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(run, ("manual".to_string(), 5, 5, None, true));
    let total: i64 = sqlx::query_scalar("select count(*) from deliverables")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 5);
}

#[sqlx::test(migrations = "./migrations")]
async fn maps_statuses_from_the_configuration(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    sync(&state_for(&pool, &mock).await).await;

    for (key, status, jira_status) in [
        ("DEV-1", "in_progress", "En curso"),
        ("DEV-2", "in_review", "Code Review"),
        ("DEV-3", "delivered", "Hecho"),
        ("DEV-4", "todo", "Por hacer"),
        ("DEV-5", "cancelled", "Descartado"),
    ] {
        let row: (String, String) =
            sqlx::query_as("select status, jira_status from deliverables where jira_key = $1")
                .bind(key)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(row, (status.to_string(), jira_status.to_string()), "{key}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn maps_the_owner_only_when_the_account_is_known(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    sqlx::query("update users set jira_account_id = 'acc-ana' where id = $1")
        .bind(seeded.dev_a)
        .execute(&pool)
        .await
        .unwrap();
    let mock = start_mock().await;
    configure(&pool).await;
    sync(&state_for(&pool, &mock).await).await;

    let owner = |key: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<i64>>(
                "select owner_id from deliverables where jira_key = $1",
            )
            .bind(key)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(owner("DEV-1").await, Some(seeded.dev_a));
    assert_eq!(owner("DEV-3").await, Some(seeded.dev_a));
    assert_eq!(owner("DEV-2").await, None);
    assert_eq!(owner("DEV-4").await, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn fix_versions_create_the_release(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    sync(&state_for(&pool, &mock).await).await;

    let release: (String, String, Option<String>, Option<String>) = sqlx::query_as(
        "select name, jira_version_id, target_date::text, released_at::text from releases",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        release,
        (
            "Release 1.0".to_string(),
            "10001".to_string(),
            Some("2027-02-01".to_string()),
            None
        )
    );
    let linked: String = sqlx::query_scalar(
        "select r.name from deliverables d join releases r on r.id = d.release_id where d.jira_key = 'DEV-1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, "Release 1.0");
}

#[sqlx::test(migrations = "./migrations")]
async fn repeating_the_sync_changes_nothing(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;
    sync(&state).await;
    let changes: i64 = sqlx::query_scalar("select count(*) from date_changes")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(
        sync(&state).await,
        SyncOutcome::Completed {
            read: 5,
            changed: 0
        }
    );
    let after: i64 = sqlx::query_scalar("select count(*) from date_changes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(changes, after);
    let requests: i64 = sqlx::query_scalar("select count(*) from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(requests, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn new_issues_take_their_due_date_as_the_initial_commitment(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    sync(&state_for(&pool, &mock).await).await;

    let committed = text_of(
        &pool,
        "select committed_date::text from deliverables where jira_key = $1",
        "DEV-4",
    )
    .await;
    assert_eq!(committed.as_deref(), Some("2027-02-10"));
    let change: (String, String, Option<i64>, Option<String>) = sqlx::query_as(
        "select c.reason_category, c.source, c.changed_by, c.old_date::text
         from date_changes c join deliverables d on d.id = c.deliverable_id where d.jira_key = 'DEV-4'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        change,
        ("initial".to_string(), "jira".to_string(), None, None)
    );
    let empty = text_of(
        &pool,
        "select committed_date::text from deliverables where jira_key = $1",
        "DEV-2",
    )
    .await;
    assert_eq!(empty, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_changed_due_date_becomes_a_request_and_reverting_removes_it(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;
    sync(&state).await;

    mock.set_duedate("DEV-1", "2027-01-22");
    assert_eq!(
        sync(&state).await,
        SyncOutcome::Completed {
            read: 5,
            changed: 1
        }
    );
    let request: (String, Option<String>, String, String, String) = sqlx::query_as(
        "select r.field, r.old_date::text, r.new_date::text, r.source, r.status
         from date_change_requests r join deliverables d on d.id = r.deliverable_id where d.jira_key = 'DEV-1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        request,
        (
            "committed".to_string(),
            Some("2027-01-15".to_string()),
            "2027-01-22".to_string(),
            "jira".to_string(),
            "pending".to_string()
        )
    );
    let committed = text_of(
        &pool,
        "select committed_date::text from deliverables where jira_key = $1",
        "DEV-1",
    )
    .await;
    assert_eq!(committed.as_deref(), Some("2027-01-15"));

    mock.set_duedate("DEV-1", "2027-01-29");
    sync(&state).await;
    let moved: String = sqlx::query_scalar("select new_date::text from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(moved, "2027-01-29");

    mock.set_duedate("DEV-1", "2027-01-15");
    sync(&state).await;
    let left: i64 = sqlx::query_scalar("select count(*) from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_dismissed_request_does_not_return_until_jira_changes_again(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;
    sync(&state).await;
    mock.set_duedate("DEV-1", "2027-01-22");
    sync(&state).await;
    sqlx::query(
        "update date_change_requests set status = 'dismissed', resolved_by = $1, resolved_at = now()",
    )
    .bind(seeded.tl)
    .execute(&pool)
    .await
    .unwrap();

    sync(&state).await;
    let pending: i64 =
        sqlx::query_scalar("select count(*) from date_change_requests where status = 'pending'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pending, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn delivery_day_comes_from_the_changelog_then_the_resolution(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;
    sync(&state).await;

    let delivered = |key: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>(
                "select delivered_on::text from deliverables where jira_key = $1",
            )
            .bind(key)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(delivered("DEV-3").await.as_deref(), Some("2027-01-09"));
    assert_eq!(delivered("DEV-5").await.as_deref(), None);
    assert_eq!(delivered("DEV-1").await, None);

    let lookups = mock.state.changelogs.load(Ordering::SeqCst);
    sync(&state).await;
    assert_eq!(mock.state.changelogs.load(Ordering::SeqCst), lookups);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_unauthorized_response_is_recorded_as_an_error(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    mock.fail_with(Some(StatusCode::UNAUTHORIZED));
    let state = state_for(&pool, &mock).await;

    let outcome = sync(&state).await;
    assert!(matches!(outcome, SyncOutcome::Failed(ref message) if message.contains("credencial")));
    let run: (Option<String>, bool) =
        sqlx::query_as("select error, finished_at is not null from jira_sync_runs")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        run.0
            .is_some_and(|error| error.contains("credencial inválida"))
    );
    assert!(run.1);
    assert_eq!(mock.state.searches.load(Ordering::SeqCst), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_rate_limited_request_is_retried_once(pool: PgPool) {
    let mock = start_mock().await;
    configure(&pool).await;
    mock.state.rate_limit_once.store(true, Ordering::SeqCst);
    let state = state_for(&pool, &mock).await;

    let started = std::time::Instant::now();
    assert_eq!(
        sync(&state).await,
        SyncOutcome::Completed {
            read: 5,
            changed: 5
        }
    );
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(mock.state.searches.load(Ordering::SeqCst), 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn nothing_runs_without_configuration_or_while_another_run_holds_the_lock(pool: PgPool) {
    let mock = start_mock().await;
    let state = state_for(&pool, &mock).await;
    assert_eq!(sync(&state).await, SyncOutcome::Disabled);
    let runs: i64 = sqlx::query_scalar("select count(*) from jira_sync_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs, 0);

    configure(&pool).await;
    let guard = state.sync_lock.lock().await;
    assert_eq!(sync(&state).await, SyncOutcome::AlreadyRunning);
    drop(guard);

    let bare = test_state_with(pool.clone(), None).await;
    assert_eq!(sync(&bare).await, SyncOutcome::Disabled);
}

#[sqlx::test(migrations = "./migrations")]
async fn interrupted_runs_are_closed_on_startup(pool: PgPool) {
    sqlx::query("insert into jira_sync_runs (trigger) values ('schedule')")
        .execute(&pool)
        .await
        .unwrap();
    jira::mark_interrupted_runs(&pool).await.unwrap();
    let run: (Option<String>, bool) =
        sqlx::query_as("select error, finished_at is not null from jira_sync_runs")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(run, (Some("interrupted".to_string()), true));
}

#[sqlx::test(migrations = "./migrations")]
async fn jira_page_says_not_configured_without_credentials(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;

    let page = body_text(get_as(app.clone(), "/jira", &tl).await).await;
    assert!(page.contains("Jira no está configurado"));
    let test = body_text(
        common::request_as(
            app.clone(),
            axum::http::Method::POST,
            "/jira/test",
            Some(&tl),
            &[],
        )
        .await,
    )
    .await;
    assert!(test.contains("Jira no está configurado en el servicio"));
    let sync = post_form(app, "/jira/sync", &[], Some(&tl)).await;
    assert_eq!(sync.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_saves_the_configuration_tests_and_starts_a_sync(pool: PgPool) {
    common::seed_users(&pool).await;
    let mock = start_mock().await;
    let state = state_for(&pool, &mock).await;
    let app = build_app(state.clone());
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;

    let blocked = post_form(app.clone(), "/jira/sync", &[], Some(&tl)).await;
    assert_eq!(blocked.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let saved = post_form(
        app.clone(),
        "/jira/config",
        &[
            ("jql", "project = DEV"),
            ("enabled", "true"),
            ("review_statuses", "Code Review, QA"),
            ("delivered_statuses", "Listo para QA"),
            ("cancelled_statuses", "Descartado"),
        ],
        Some(&tl),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let stored: Vec<String> = sqlx::query_scalar("select unnest(review_statuses) from jira_config")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(stored, ["Code Review", "QA"]);

    let test = body_text(post_form(app.clone(), "/jira/test", &[], Some(&tl)).await).await;
    assert!(test.contains("Conexión correcta como Cuenta de Prueba"));

    let started = post_form(app.clone(), "/jira/sync", &[], Some(&tl)).await;
    assert_eq!(started.status(), StatusCode::OK);
    assert!(body_text(started).await.contains("id=\"jira-status\""));
    for _ in 0..50 {
        if state.sync_lock.try_lock().is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let status = body_text(get_as(app.clone(), "/jira/status", &tl).await).await;
    assert!(status.contains("Correcta"));
    assert!(status.contains("5 leídas"));
    assert!(!status.contains("hx-get"));
    let page = body_text(get_as(app, "/jira", &tl).await).await;
    assert!(page.contains("Manual"));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_tl_entering_the_portal_triggers_a_stale_sync(pool: PgPool) {
    common::seed_users(&pool).await;
    let mock = start_mock().await;
    configure(&pool).await;
    let state = state_for(&pool, &mock).await;
    let app = build_app(state);
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let dev = login(app.clone(), "dev.a@test.local", PASSWORD).await;

    get_as(app.clone(), "/", &dev).await;
    let none: i64 = sqlx::query_scalar("select count(*) from jira_sync_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(none, 0);

    let home = body_text(get_as(app.clone(), "/", &tl).await).await;
    assert!(home.contains("id=\"jira-status\""));
    let mut triggers: Vec<String> = Vec::new();
    for _ in 0..50 {
        triggers =
            sqlx::query_scalar("select trigger from jira_sync_runs where finished_at is not null")
                .fetch_all(&pool)
                .await
                .unwrap();
        if !triggers.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(triggers, ["login"]);

    get_as(app, "/", &tl).await;
    let runs: i64 = sqlx::query_scalar("select count(*) from jira_sync_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs, 1);
}
