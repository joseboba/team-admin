mod common;

use axum::http::StatusCode;
use common::{PASSWORD, body_text, get_as, login, post_form};
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn migration_keeps_existing_deliverables_readable_and_editable(pool: PgPool) {
    let migrator = sqlx::migrate!("./migrations");
    migrator.run_to(5, &pool).await.unwrap();
    sqlx::query("insert into releases (name, jira_version_id) values ('Vieja', '10001')")
        .execute(&pool)
        .await
        .unwrap();
    let id: i64 = sqlx::query_scalar(
        "insert into deliverables (title, jira_key, jira_status, jira_due_date, jira_parent_key)
         values ('Previo', 'F2026-250', 'In Progress', '2027-03-01', 'F2026-1') returning id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into date_change_requests (deliverable_id, field, old_date, new_date, source)
         values ($1, 'committed', '2027-03-01', '2027-03-09', 'jira')",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();

    migrator.run(&pool).await.unwrap();

    let key: Option<String> = sqlx::query_scalar("select jira_key from deliverables where id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(key.as_deref(), Some("F2026-250"));
    let leftovers: i64 = sqlx::query_scalar("select count(*) from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(leftovers, 0);
    let dropped: i64 = sqlx::query_scalar(
        "select count(*) from information_schema.columns
         where table_name in ('deliverables', 'releases', 'users') and column_name like 'jira\\_%'
           and column_name <> 'jira_key'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dropped, 0);

    common::seed_users(&pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let detail = body_text(get_as(app.clone(), &format!("/deliverables/{id}"), &tl).await).await;
    assert!(detail.contains("F2026-250"));
    let saved = post_form(
        app,
        &format!("/deliverables/{id}"),
        &[
            ("title", "Previo editado"),
            ("jira_key", "PAP-1234"),
            ("progress", "0"),
        ],
        Some(&tl),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let row: (String, Option<String>) =
        sqlx::query_as("select title, jira_key from deliverables where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        ("Previo editado".to_string(), Some("PAP-1234".to_string()))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_edits_every_deliverable_field_including_the_story_key(pool: PgPool) {
    let seeded = common::seed_users(&pool).await;
    sqlx::query("insert into releases (name) values ('R1')")
        .execute(&pool)
        .await
        .unwrap();
    let release: i64 = sqlx::query_scalar("select id from releases")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("insert into deliverables (title, jira_key) values ('Otro', 'F2026-300')")
        .execute(&pool)
        .await
        .unwrap();
    let id: i64 =
        sqlx::query_scalar("insert into deliverables (title) values ('Base') returning id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let owner = seeded.dev_a.to_string();
    let release = release.to_string();

    let form = |key: &'static str| {
        [
            ("title", "Completo"),
            ("jira_key", key),
            ("pap_key", "PAP-9"),
            ("estimate_days", "3"),
            ("owner_id", owner.as_str()),
            ("release_id", release.as_str()),
            ("color", "violet"),
            ("progress", "0"),
        ]
    };
    let bad = post_form(
        app.clone(),
        &format!("/deliverables/{id}"),
        &form("sin guion"),
        Some(&tl),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let taken = post_form(
        app.clone(),
        &format!("/deliverables/{id}"),
        &form("F2026-300"),
        Some(&tl),
    )
    .await;
    assert_eq!(taken.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let ok = post_form(
        app.clone(),
        &format!("/deliverables/{id}"),
        &form("F2026-250"),
        Some(&tl),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::SEE_OTHER);

    let text: (String, Option<String>, Option<String>) =
        sqlx::query_as("select title, jira_key, pap_key from deliverables where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(text.0, "Completo");
    assert_eq!(text.1.as_deref(), Some("F2026-250"));
    assert_eq!(text.2.as_deref(), Some("PAP-9"));
    let links: (Option<i64>, Option<i64>, Option<String>) =
        sqlx::query_as("select owner_id, release_id, color from deliverables where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(links.0, Some(seeded.dev_a));
    assert!(links.1.is_some());
    assert_eq!(links.2.as_deref(), Some("violet"));

    let edit = body_text(get_as(app, &format!("/deliverables/{id}/edit"), &tl).await).await;
    assert!(edit.contains("Historia") && edit.contains("value=\"F2026-250\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn jira_routes_no_longer_exist(pool: PgPool) {
    common::seed_users(&pool).await;
    let app = common::test_app(pool).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    for path in ["/jira", "/jira/status"] {
        let response = get_as(app.clone(), path, &tl).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}
