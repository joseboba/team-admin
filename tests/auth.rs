mod common;

use axum::http::{Method, StatusCode};
use common::{PASSWORD, body_text, get_as, insert_user, location, login, post_form, request_as};
use portal_equipo::auth::{self, Role};
use sqlx::PgPool;

const ALL: &[Role] = &[Role::Tl, Role::Manager, Role::Dev];
const TL: &[Role] = &[Role::Tl];
const TL_DEV: &[Role] = &[Role::Tl, Role::Dev];
const DEV: &[Role] = &[Role::Dev];
const TL_MANAGER: &[Role] = &[Role::Tl, Role::Manager];

const ROUTES: &[(Method, &str, &[Role])] = &[
    (Method::GET, "/", ALL),
    (Method::GET, "/calendar/day?date=2027-01-01", ALL),
    (Method::GET, "/calendar/new", TL_DEV),
    (Method::GET, "/account/password", ALL),
    (Method::POST, "/account/password", ALL),
    (Method::GET, "/admin/users", TL),
    (Method::GET, "/admin/users/new", TL),
    (Method::POST, "/admin/users", TL),
    (Method::GET, "/admin/users/999999", TL),
    (Method::POST, "/admin/users/999999", TL),
    (Method::POST, "/admin/users/999999/role", TL),
    (Method::GET, "/admin/users/999999/disable", TL),
    (Method::POST, "/admin/users/999999/active", TL),
    (Method::GET, "/admin/users/999999/reset-password", TL),
    (Method::POST, "/admin/users/999999/reset-password", TL),
    (Method::GET, "/absences", TL_DEV),
    (Method::POST, "/absences", TL_DEV),
    (Method::GET, "/absences/new", TL_DEV),
    (Method::POST, "/absences/999999", TL_DEV),
    (Method::GET, "/absences/999999/edit", TL_DEV),
    (Method::GET, "/absences/999999/delete", TL_DEV),
    (Method::POST, "/absences/999999/delete", TL_DEV),
    (Method::GET, "/absences/calendar", ALL),
    (Method::GET, "/absences/balances", TL_MANAGER),
    (Method::GET, "/absences/inbox", TL),
    (Method::POST, "/absences/999999/approve", TL),
    (Method::POST, "/absences/999999/reject", TL),
    (Method::GET, "/admin/absence-types", TL),
    (Method::GET, "/admin/absence-types/new", TL),
    (Method::POST, "/admin/absence-types", TL),
    (Method::GET, "/admin/absence-types/999999/edit", TL),
    (Method::POST, "/admin/absence-types/999999", TL),
    (Method::GET, "/admin/absence-types/999999/delete", TL),
    (Method::POST, "/admin/absence-types/999999/delete", TL),
    (Method::GET, "/admin/quotas", TL),
    (Method::GET, "/admin/quotas/new", TL),
    (Method::POST, "/admin/quotas", TL),
    (Method::GET, "/admin/quotas/1/1/2027-01-01/edit", TL),
    (Method::POST, "/admin/quotas/1/1/2027-01-01", TL),
    (Method::GET, "/admin/quotas/1/1/2027-01-01/delete", TL),
    (Method::POST, "/admin/quotas/1/1/2027-01-01/delete", TL),
    (Method::GET, "/holidays", ALL),
    (Method::GET, "/holidays/new", TL),
    (Method::POST, "/holidays", TL),
    (Method::GET, "/holidays/GT/2027-01-01/edit", TL),
    (Method::POST, "/holidays/GT/2027-01-01", TL),
    (Method::GET, "/holidays/GT/2027-01-01/delete", TL),
    (Method::POST, "/holidays/GT/2027-01-01/delete", TL),
    (Method::GET, "/admin/countries", TL),
    (Method::GET, "/admin/countries/new", TL),
    (Method::POST, "/admin/countries", TL),
    (Method::GET, "/admin/countries/GT/edit", TL),
    (Method::POST, "/admin/countries/GT", TL),
    (Method::GET, "/admin/countries/GT/delete", TL),
    (Method::POST, "/admin/countries/GT/delete", TL),
    (Method::GET, "/deliverables", ALL),
    (Method::GET, "/deliverables/new", TL),
    (Method::POST, "/deliverables", TL),
    (Method::GET, "/deliverables/999999", ALL),
    (Method::GET, "/deliverables/999999/edit", TL),
    (Method::POST, "/deliverables/999999", TL),
    (Method::GET, "/deliverables/999999/status", TL_DEV),
    (Method::POST, "/deliverables/999999/status", TL_DEV),
    (Method::GET, "/deliverables/999999/dates", TL_DEV),
    (Method::POST, "/deliverables/999999/dates", TL),
    (Method::POST, "/deliverables/999999/date-requests", DEV),
    (Method::GET, "/deliverables/999999/delete", TL),
    (Method::POST, "/deliverables/999999/delete", TL),
    (Method::GET, "/date-requests", TL),
    (Method::GET, "/date-requests/999999/approve", TL),
    (Method::POST, "/date-requests/999999/approve", TL),
    (Method::GET, "/date-requests/999999/dismiss", TL),
    (Method::POST, "/date-requests/999999/dismiss", TL),
    (Method::GET, "/releases", ALL),
    (Method::GET, "/releases/new", TL),
    (Method::POST, "/releases", TL),
    (Method::GET, "/releases/999999", ALL),
    (Method::GET, "/releases/999999/edit", TL),
    (Method::POST, "/releases/999999", TL),
    (Method::GET, "/releases/999999/delete", TL),
    (Method::POST, "/releases/999999/delete", TL),
    (Method::GET, "/jira", TL),
    (Method::POST, "/jira/config", TL),
    (Method::POST, "/jira/test", TL),
    (Method::POST, "/jira/sync", TL),
    (Method::GET, "/jira/status", TL),
];

#[sqlx::test(migrations = "./migrations")]
async fn authorization_matrix(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let sessions = [
        (
            Role::Tl,
            login(app.clone(), "tl@test.local", PASSWORD).await,
        ),
        (
            Role::Manager,
            login(app.clone(), "manager@test.local", PASSWORD).await,
        ),
        (
            Role::Dev,
            login(app.clone(), "dev.a@test.local", PASSWORD).await,
        ),
    ];

    for (method, path, allowed) in ROUTES {
        let anonymous = request_as(app.clone(), method.clone(), path, None, &[]).await;
        assert_eq!(
            anonymous.status(),
            StatusCode::SEE_OTHER,
            "{method} {path} anonymous"
        );
        assert_eq!(
            location(&anonymous).as_deref(),
            Some("/login"),
            "{method} {path} anonymous"
        );

        for (role, cookie) in &sessions {
            let response = request_as(app.clone(), method.clone(), path, Some(cookie), &[]).await;
            let status = response.status();
            if allowed.contains(role) {
                let to_login = status == StatusCode::SEE_OTHER
                    && location(&response).as_deref() == Some("/login");
                assert!(
                    status != StatusCode::FORBIDDEN && !to_login,
                    "{method} {path} {role:?} got {status}"
                );
            } else {
                assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} {role:?}");
            }
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn anonymous_htmx_request_gets_hx_redirect(pool: PgPool) {
    let app = common::test_app(pool).await;
    let response = common::send(
        app,
        axum::http::Request::get("/admin/users")
            .header("hx-request", "true")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get("hx-redirect").unwrap(), "/login");
}

#[sqlx::test(migrations = "./migrations")]
async fn login_succeeds_and_fails(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;

    let ok = post_form(
        app.clone(),
        "/login",
        &[("email", "  TL@test.local "), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(ok.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&ok).as_deref(), Some("/"));
    assert!(common::session_cookie(&ok).is_some());

    let wrong = post_form(
        app.clone(),
        "/login",
        &[("email", "tl@test.local"), ("password", "nope")],
        None,
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(
        body_text(wrong)
            .await
            .contains("Correo o contraseña incorrectos")
    );

    let unknown = post_form(
        app,
        "/login",
        &[("email", "ghost@test.local"), ("password", "nope")],
        None,
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);
    assert!(
        body_text(unknown)
            .await
            .contains("Correo o contraseña incorrectos")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn five_failures_lock_the_account(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    for _ in 0..5 {
        let response = post_form(
            app.clone(),
            "/login",
            &[("email", "dev.a@test.local"), ("password", "bad")],
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    let locked = post_form(
        app.clone(),
        "/login",
        &[("email", "dev.a@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(locked.status(), StatusCode::UNAUTHORIZED);
    assert!(common::session_cookie(&locked).is_none());

    let minutes: f64 = sqlx::query_scalar(
        "select (extract(epoch from locked_until - now()) / 60)::float8 from users where email = 'dev.a@test.local'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        minutes > 14.0 && minutes <= 15.0,
        "locked for {minutes} minutes"
    );

    sqlx::query("update users set locked_until = now() - interval '1 minute' where email = 'dev.a@test.local'")
        .execute(&pool)
        .await
        .unwrap();
    let unlocked = post_form(
        app,
        "/login",
        &[("email", "dev.a@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(unlocked.status(), StatusCode::SEE_OTHER);
}

#[sqlx::test(migrations = "./migrations")]
async fn temporary_password_forces_a_change(pool: PgPool) {
    insert_user(&pool, "Nuevo Dev", "new@test.local", Role::Dev, true).await;
    let app = common::test_app(pool).await;

    let response = post_form(
        app.clone(),
        "/login",
        &[("email", "new@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(location(&response).as_deref(), Some("/account/password"));
    let cookie = common::session_cookie(&response).unwrap();

    let home = get_as(app.clone(), "/", &cookie).await;
    assert_eq!(home.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&home).as_deref(), Some("/account/password"));
    let users = get_as(app.clone(), "/admin/users", &cookie).await;
    assert_eq!(location(&users).as_deref(), Some("/account/password"));
    assert_eq!(
        get_as(app.clone(), "/account/password", &cookie)
            .await
            .status(),
        StatusCode::OK
    );

    let mismatch = post_form(
        app.clone(),
        "/account/password",
        &[
            ("current", PASSWORD),
            ("new", "a-brand-new-pass"),
            ("confirm", "different-pass-1"),
        ],
        Some(&cookie),
    )
    .await;
    assert_eq!(mismatch.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let short = post_form(
        app.clone(),
        "/account/password",
        &[
            ("current", PASSWORD),
            ("new", "short"),
            ("confirm", "short"),
        ],
        Some(&cookie),
    )
    .await;
    assert_eq!(short.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let wrong_current = post_form(
        app.clone(),
        "/account/password",
        &[
            ("current", "wrong"),
            ("new", "a-brand-new-pass"),
            ("confirm", "a-brand-new-pass"),
        ],
        Some(&cookie),
    )
    .await;
    assert_eq!(wrong_current.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let changed = post_form(
        app.clone(),
        "/account/password",
        &[
            ("current", PASSWORD),
            ("new", "a-brand-new-pass"),
            ("confirm", "a-brand-new-pass"),
        ],
        Some(&cookie),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&changed).as_deref(), Some("/"));
    assert_eq!(
        get_as(app.clone(), "/", &cookie).await.status(),
        StatusCode::OK
    );

    let relogin = post_form(
        app,
        "/login",
        &[
            ("email", "new@test.local"),
            ("password", "a-brand-new-pass"),
        ],
        None,
    )
    .await;
    assert_eq!(location(&relogin).as_deref(), Some("/"));
}

#[sqlx::test(migrations = "./migrations")]
async fn logout_ends_the_session(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let cookie = login(app.clone(), "dev.a@test.local", PASSWORD).await;
    assert_eq!(
        get_as(app.clone(), "/", &cookie).await.status(),
        StatusCode::OK
    );

    let response = post_form(app.clone(), "/logout", &[], Some(&cookie)).await;
    assert_eq!(location(&response).as_deref(), Some("/login"));
    let after = get_as(app, "/", &cookie).await;
    assert_eq!(location(&after).as_deref(), Some("/login"));
}

#[sqlx::test(migrations = "./migrations")]
async fn post_requires_same_origin_headers(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let form = common::encode_form(&[("email", "tl@test.local"), ("password", PASSWORD)]);
    let build = |headers: &[(&str, &str)]| {
        let mut builder = axum::http::Request::post("/login")
            .header("content-type", "application/x-www-form-urlencoded");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(axum::body::Body::from(form.clone())).unwrap()
    };

    let none = common::send(app.clone(), build(&[])).await;
    assert_eq!(none.status(), StatusCode::FORBIDDEN);
    let cross_site = common::send(app.clone(), build(&[("sec-fetch-site", "cross-site")])).await;
    assert_eq!(cross_site.status(), StatusCode::FORBIDDEN);
    let foreign_origin =
        common::send(app.clone(), build(&[("origin", "http://evil.example")])).await;
    assert_eq!(foreign_origin.status(), StatusCode::FORBIDDEN);
    let same_origin = common::send(app.clone(), build(&[("sec-fetch-site", "same-origin")])).await;
    assert_eq!(same_origin.status(), StatusCode::SEE_OTHER);
    let origin_header = common::send(app, build(&[("origin", "http://localhost")])).await;
    assert_eq!(origin_header.status(), StatusCode::SEE_OTHER);
}

#[sqlx::test(migrations = "./migrations")]
async fn bootstrap_creates_the_first_tl_once(pool: PgPool) {
    let mut config = common::test_config();
    config.bootstrap_tl = Some(portal_equipo::config::BootstrapTl {
        email: "boss@test.local".to_string(),
        name: "Boss".to_string(),
        password: "bootstrap-password-1".to_string(),
    });

    auth::bootstrap_tl(&pool, &config).await.unwrap();
    let (count, hash, must_change): (i64, String, bool) = sqlx::query_as(
        "select count(*), max(password_hash), bool_and(must_change_password) from users where role = 'tl' and active",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    assert!(must_change);

    auth::bootstrap_tl(&pool, &config).await.unwrap();
    let (count_again, hash_again): (i64, String) =
        sqlx::query_as("select count(*), max(password_hash) from users")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count_again, 1);
    assert_eq!(hash, hash_again);

    let app = common::test_app(pool).await;
    let response = post_form(
        app,
        "/login",
        &[
            ("email", "boss@test.local"),
            ("password", "bootstrap-password-1"),
        ],
        None,
    )
    .await;
    assert_eq!(location(&response).as_deref(), Some("/account/password"));
}
