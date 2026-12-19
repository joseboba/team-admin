#![allow(dead_code)]

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::header::{CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE};
use axum::http::{Method, Request, Response};
use portal_equipo::auth::{Role, hash_password};
use portal_equipo::build_app;
use portal_equipo::config::Config;
use portal_equipo::jira::client::JiraClient;
use portal_equipo::state::AppState;
use sqlx::PgPool;
use tokio::sync::Mutex;
use tower::ServiceExt;
use tower_sessions_sqlx_store::PostgresStore;

pub const PASSWORD: &str = "correct-horse-1";

pub struct Seeded {
    pub tl: i64,
    pub manager: i64,
    pub dev_a: i64,
    pub dev_b: i64,
}

pub fn test_config() -> Config {
    Config {
        database_url: String::new(),
        port: 8080,
        public_url: "http://localhost".to_string(),
        timezone: "America/Guatemala".to_string(),
        cookie_secure: false,
        bootstrap_tl: None,
        jira: None,
        jira_sync_interval_minutes: 30,
    }
}

pub async fn test_state_with(pool: PgPool, jira: Option<JiraClient>) -> AppState {
    let session_store = PostgresStore::new(pool.clone());
    session_store.migrate().await.unwrap();
    AppState {
        pool,
        config: Arc::new(test_config()),
        session_store,
        jira,
        sync_lock: Arc::new(Mutex::new(())),
    }
}

pub async fn test_state(pool: PgPool) -> AppState {
    test_state_with(pool, None).await
}

pub async fn test_app(pool: PgPool) -> Router {
    build_app(test_state(pool).await)
}

pub async fn insert_user(
    pool: &PgPool,
    name: &str,
    email: &str,
    role: Role,
    must_change_password: bool,
) -> i64 {
    let hash = hash_password(PASSWORD.to_string()).await.unwrap();
    sqlx::query_scalar(
        "insert into users (name, email, password_hash, role, must_change_password)
         values ($1, $2, $3, $4, $5) returning id",
    )
    .bind(name)
    .bind(email)
    .bind(hash)
    .bind(role.as_str())
    .bind(must_change_password)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub async fn seed_users(pool: &PgPool) -> Seeded {
    Seeded {
        tl: insert_user(pool, "Tina Lead", "tl@test.local", Role::Tl, false).await,
        manager: insert_user(
            pool,
            "Mario Manager",
            "manager@test.local",
            Role::Manager,
            false,
        )
        .await,
        dev_a: insert_user(pool, "Ana Dev", "dev.a@test.local", Role::Dev, false).await,
        dev_b: insert_user(pool, "Beto Dev", "dev.b@test.local", Role::Dev, false).await,
    }
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub fn encode_form(form: &[(&str, &str)]) -> String {
    form.iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

pub async fn send(app: Router, request: Request<Body>) -> Response<Body> {
    app.oneshot(request).await.unwrap()
}

pub async fn get(app: Router, path: &str) -> Response<Body> {
    send(app, Request::get(path).body(Body::empty()).unwrap()).await
}

pub async fn get_as(app: Router, path: &str, cookie: &str) -> Response<Body> {
    send(
        app,
        Request::get(path)
            .header(COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

pub async fn request_as(
    app: Router,
    method: Method,
    path: &str,
    cookie: Option<&str>,
    form: &[(&str, &str)],
) -> Response<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("origin", "http://localhost")
        .header("sec-fetch-site", "same-origin");
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    send(app, builder.body(Body::from(encode_form(form))).unwrap()).await
}

pub async fn htmx_get(app: Router, path: &str, cookie: &str) -> Response<Body> {
    send(
        app,
        Request::get(path)
            .header(COOKIE, cookie)
            .header("hx-request", "true")
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

pub async fn htmx_post(
    app: Router,
    path: &str,
    form: &[(&str, &str)],
    cookie: &str,
) -> Response<Body> {
    send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("origin", "http://localhost")
            .header("sec-fetch-site", "same-origin")
            .header("hx-request", "true")
            .header(COOKIE, cookie)
            .body(Body::from(encode_form(form)))
            .unwrap(),
    )
    .await
}

pub fn header(response: &Response<Body>, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .map(|value| value.to_str().unwrap().to_string())
}

pub async fn post_form(
    app: Router,
    path: &str,
    form: &[(&str, &str)],
    cookie: Option<&str>,
) -> Response<Body> {
    request_as(app, Method::POST, path, cookie, form).await
}

pub async fn login(app: Router, email: &str, password: &str) -> String {
    let response = post_form(
        app,
        "/login",
        &[("email", email), ("password", password)],
        None,
    )
    .await;
    session_cookie(&response).expect("login did not set a session cookie")
}

pub fn session_cookie(response: &Response<Body>) -> Option<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("portal_sid="))
        .map(|value| value.split(';').next().unwrap().to_string())
}

pub fn location(response: &Response<Body>) -> Option<String> {
    response
        .headers()
        .get(LOCATION)
        .map(|value| value.to_str().unwrap().to_string())
}

pub async fn body_text(response: Response<Body>) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}
