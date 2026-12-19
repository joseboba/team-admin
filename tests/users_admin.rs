mod common;

use axum::http::StatusCode;
use common::{PASSWORD, body_text, get_as, location, login, post_form};
use sqlx::PgPool;

fn temp_password(html: &str) -> String {
    let start = html.find("class=\"secret\">").unwrap() + "class=\"secret\">".len();
    let end = html[start..].find("</span>").unwrap();
    html[start..start + end].to_string()
}

async fn create_dev(app: axum::Router, tl_cookie: &str, email: &str) -> String {
    let response = post_form(
        app,
        "/admin/users",
        &[
            ("name", "Nueva Persona"),
            ("email", email),
            ("role", "dev"),
            ("specialty", "Backend"),
            ("country_code", "GT"),
        ],
        Some(tl_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    temp_password(&body_text(response).await)
}

async fn user_id(pool: &PgPool, email: &str) -> i64 {
    sqlx::query_scalar("select id from users where email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_creates_a_user_with_a_one_time_temporary_password(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;

    let password = create_dev(app.clone(), &tl, "  Nueva@Test.local ").await;
    assert_eq!(password.len(), 14);

    let login_response = post_form(
        app.clone(),
        "/login",
        &[("email", "nueva@test.local"), ("password", &password)],
        None,
    )
    .await;
    assert_eq!(
        location(&login_response).as_deref(),
        Some("/account/password")
    );

    let list = body_text(get_as(app.clone(), "/admin/users", &tl).await).await;
    assert!(list.contains("nueva@test.local"));
    assert!(!list.contains(&password));

    let duplicate = post_form(
        app,
        "/admin/users",
        &[
            ("name", "Otra"),
            ("email", "nueva@test.local"),
            ("role", "dev"),
            ("specialty", ""),
            ("country_code", "GT"),
        ],
        Some(&tl),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_edits_user_data_and_country(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    sqlx::query("insert into countries (code, name) values ('MX', 'Mexico')")
        .execute(&pool)
        .await
        .unwrap();
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let path = format!("/admin/users/{}", seeded.dev_a);

    let form = get_as(app.clone(), &path, &tl).await;
    assert_eq!(form.status(), StatusCode::OK);
    assert!(body_text(form).await.contains("Mexico"));

    let updated = post_form(
        app.clone(),
        &path,
        &[
            ("name", "Ana Renombrada"),
            ("email", "ana.nueva@test.local"),
            ("specialty", "Android"),
            ("country_code", "mx"),
        ],
        Some(&tl),
    )
    .await;
    assert_eq!(location(&updated).as_deref(), Some("/admin/users"));
    let (name, email, specialty, country): (String, String, String, String) =
        sqlx::query_as("select name, email, specialty, country_code from users where id = $1")
            .bind(seeded.dev_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (
            name.as_str(),
            email.as_str(),
            specialty.as_str(),
            country.as_str()
        ),
        ("Ana Renombrada", "ana.nueva@test.local", "Android", "MX")
    );

    let unknown_country = post_form(
        app.clone(),
        &path,
        &[
            ("name", "Ana"),
            ("email", "ana.nueva@test.local"),
            ("specialty", ""),
            ("country_code", "ZZ"),
        ],
        Some(&tl),
    )
    .await;
    assert_eq!(unknown_country.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let missing = get_as(app, "/admin/users/999999", &tl).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn disabling_a_dev_closes_the_live_session(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let dev = login(app.clone(), "dev.a@test.local", PASSWORD).await;
    assert_eq!(
        get_as(app.clone(), "/", &dev).await.status(),
        StatusCode::OK
    );

    let response = post_form(
        app.clone(),
        &format!("/admin/users/{}/active", seeded.dev_a),
        &[("active", "false")],
        Some(&tl),
    )
    .await;
    assert_eq!(location(&response).as_deref(), Some("/admin/users"));

    let after = get_as(app.clone(), "/", &dev).await;
    assert_eq!(after.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&after).as_deref(), Some("/login"));

    let blocked = post_form(
        app.clone(),
        "/login",
        &[("email", "dev.a@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::UNAUTHORIZED);

    post_form(
        app.clone(),
        &format!("/admin/users/{}/active", seeded.dev_a),
        &[("active", "true")],
        Some(&tl),
    )
    .await;
    let back = post_form(
        app,
        "/login",
        &[("email", "dev.a@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(back.status(), StatusCode::SEE_OTHER);
}

#[sqlx::test(migrations = "./migrations")]
async fn resetting_the_password_closes_sessions_and_forces_a_change(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let dev = login(app.clone(), "dev.b@test.local", PASSWORD).await;

    let response = post_form(
        app.clone(),
        &format!("/admin/users/{}/reset-password", seeded.dev_b),
        &[],
        Some(&tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let password = temp_password(&body_text(response).await);

    let after = get_as(app.clone(), "/", &dev).await;
    assert_eq!(location(&after).as_deref(), Some("/login"));

    let old = post_form(
        app.clone(),
        "/login",
        &[("email", "dev.b@test.local"), ("password", PASSWORD)],
        None,
    )
    .await;
    assert_eq!(old.status(), StatusCode::UNAUTHORIZED);

    let fresh = post_form(
        app,
        "/login",
        &[("email", "dev.b@test.local"), ("password", &password)],
        None,
    )
    .await;
    assert_eq!(location(&fresh).as_deref(), Some("/account/password"));
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_the_role_closes_the_session_and_applies_on_next_login(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let dev = login(app.clone(), "dev.a@test.local", PASSWORD).await;
    assert!(
        body_text(get_as(app.clone(), "/", &dev).await)
            .await
            .contains("<small>Desarrollo</small>")
    );

    let response = post_form(
        app.clone(),
        &format!("/admin/users/{}/role", seeded.dev_a),
        &[("role", "manager")],
        Some(&tl),
    )
    .await;
    assert_eq!(location(&response).as_deref(), Some("/admin/users"));

    let after = get_as(app.clone(), "/", &dev).await;
    assert_eq!(location(&after).as_deref(), Some("/login"));

    let fresh = login(app.clone(), "dev.a@test.local", PASSWORD).await;
    let home = body_text(get_as(app.clone(), "/", &fresh).await).await;
    assert!(home.contains("<small>Jefatura</small>"));
    assert_eq!(
        get_as(app, "/admin/users", &fresh).await.status(),
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn the_only_tl_cannot_be_disabled_or_demoted(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let path = |action: &str| format!("/admin/users/{}/{action}", seeded.tl);

    let disable = post_form(
        app.clone(),
        &path("active"),
        &[("active", "false")],
        Some(&tl),
    )
    .await;
    assert_eq!(disable.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(disable).await.contains("al menos un tl activo"));

    let demote = post_form(app.clone(), &path("role"), &[("role", "dev")], Some(&tl)).await;
    assert_eq!(demote.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let (role, active): (String, bool) =
        sqlx::query_as("select role, active from users where id = $1")
            .bind(seeded.tl)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((role.as_str(), active), ("tl", true));
    assert_eq!(
        get_as(app.clone(), "/admin/users", &tl).await.status(),
        StatusCode::OK
    );

    let promote = post_form(
        app.clone(),
        &format!("/admin/users/{}/role", seeded.manager),
        &[("role", "tl")],
        Some(&tl),
    )
    .await;
    assert_eq!(location(&promote).as_deref(), Some("/admin/users"));

    let second_disable = post_form(
        app.clone(),
        &path("active"),
        &[("active", "false")],
        Some(&tl),
    )
    .await;
    assert_eq!(location(&second_disable).as_deref(), Some("/admin/users"));
    let after = get_as(app, "/", &tl).await;
    assert_eq!(location(&after).as_deref(), Some("/login"));
    assert_eq!(user_id(&pool, "tl@test.local").await, seeded.tl);
}

#[sqlx::test(migrations = "./migrations")]
async fn jira_account_is_saved_and_unique(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let form = |email: &'static str, account: &'static str| {
        [
            ("name", "Ana Dev"),
            ("email", email),
            ("specialty", ""),
            ("country_code", "GT"),
            ("jira_account_id", account),
        ]
    };

    let saved = post_form(
        app.clone(),
        &format!("/admin/users/{}", seeded.dev_a),
        &form("dev.a@test.local", " 5b10ac8d82e05b22cc7d4ef5 "),
        Some(&tl),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let stored: Option<String> =
        sqlx::query_scalar("select jira_account_id from users where id = $1")
            .bind(seeded.dev_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored.as_deref(), Some("5b10ac8d82e05b22cc7d4ef5"));
    let page =
        body_text(get_as(app.clone(), &format!("/admin/users/{}", seeded.dev_a), &tl).await).await;
    assert!(page.contains("value=\"5b10ac8d82e05b22cc7d4ef5\""));

    let duplicate = post_form(
        app.clone(),
        &format!("/admin/users/{}", seeded.dev_b),
        &form("dev.b@test.local", "5b10ac8d82e05b22cc7d4ef5"),
        Some(&tl),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let cleared = post_form(
        app,
        &format!("/admin/users/{}", seeded.dev_a),
        &form("dev.a@test.local", ""),
        Some(&tl),
    )
    .await;
    assert_eq!(cleared.status(), StatusCode::SEE_OTHER);
    let none: Option<String> =
        sqlx::query_scalar("select jira_account_id from users where id = $1")
            .bind(seeded.dev_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(none, None);
}
