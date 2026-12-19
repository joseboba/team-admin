mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, location, login, post_form};
use sqlx::PgPool;

struct Session {
    app: Router,
    tl: String,
    manager: String,
    dev_a: String,
    dev_b: String,
    seeded: Seeded,
}

async fn setup(pool: &PgPool) -> Session {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    Session {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        dev_b: login(app.clone(), "dev.b@test.local", PASSWORD).await,
        app,
        seeded,
    }
}

async fn insert_deliverable(
    pool: &PgPool,
    title: &str,
    owner: Option<i64>,
    committed: Option<&str>,
    internal: Option<&str>,
) -> i64 {
    sqlx::query_scalar(
        "insert into deliverables (title, owner_id, committed_date, internal_date)
         values ($1, $2, $3::text::date, $4::text::date) returning id",
    )
    .bind(title)
    .bind(owner)
    .bind(committed)
    .bind(internal)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn committed(pool: &PgPool, id: i64) -> Option<String> {
    sqlx::query_scalar("select committed_date::text from deliverables where id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn change_count(pool: &PgPool, id: i64) -> i64 {
    sqlx::query_scalar("select count(*) from date_changes where deliverable_id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn constraint(error: sqlx::Error) -> Option<String> {
    error
        .as_database_error()
        .and_then(|database| database.constraint().map(str::to_string))
}

#[sqlx::test(migrations = "./migrations")]
async fn database_rejects_date_updates_without_a_matching_change(pool: PgPool) {
    common::seed_users(&pool).await;
    let id = insert_deliverable(
        &pool,
        "Guarded",
        None,
        Some("2027-01-15"),
        Some("2027-01-12"),
    )
    .await;

    let bare = sqlx::query("update deliverables set committed_date = '2027-01-20' where id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(constraint(bare).as_deref(), Some("deliverables_date_guard"));
    let internal =
        sqlx::query("update deliverables set internal_date = '2027-01-10' where id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        constraint(internal).as_deref(),
        Some("deliverables_date_guard")
    );

    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "insert into date_changes (deliverable_id, field, old_date, new_date, reason_category, reason_note, source, changed_by)
         values ($1, 'committed', '2027-01-15', '2027-01-18', 'scope', 'Nuevo alcance', 'portal',
            (select id from users where role = 'tl'))",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    let mismatch =
        sqlx::query("update deliverables set committed_date = '2027-01-19' where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_err();
    assert_eq!(
        constraint(mismatch).as_deref(),
        Some("deliverables_date_guard")
    );
    drop(tx);

    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-15"));
}

#[sqlx::test(migrations = "./migrations")]
async fn date_changes_is_append_only(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(&pool, "Audit", None, None, None).await;
    let response = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/dates"),
        &[("field", "committed"), ("new_date", "2027-01-15")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

    let update = sqlx::query("update date_changes set reason_note = 'x'")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        constraint(update).as_deref(),
        Some("date_changes_append_only")
    );
    let delete = sqlx::query("delete from date_changes")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        constraint(delete).as_deref(),
        Some("date_changes_append_only")
    );
    let truncate = sqlx::query("truncate date_changes").execute(&pool).await;
    assert!(truncate.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_a_date_needs_a_reason_and_shows_in_history(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(
        &pool,
        "Reportes",
        None,
        Some("2027-01-15"),
        Some("2027-01-12"),
    )
    .await;
    let path = format!("/deliverables/{id}/dates");

    let without = post_form(
        session.app.clone(),
        &path,
        &[("field", "committed"), ("new_date", "2027-01-20")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(without.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let blank = post_form(
        session.app.clone(),
        &path,
        &[
            ("field", "committed"),
            ("new_date", "2027-01-20"),
            ("reason_category", "scope"),
            ("reason_note", "   "),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(blank.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-15"));
    assert_eq!(change_count(&pool, id).await, 0);

    let with = post_form(
        session.app.clone(),
        &path,
        &[
            ("field", "committed"),
            ("new_date", "2027-01-20"),
            ("reason_category", "scope"),
            ("reason_note", "El cliente sumo dos pantallas"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(with.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        location(&with).as_deref(),
        Some(format!("/deliverables/{id}").as_str())
    );
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-20"));

    let detail = body_text(
        get_as(
            session.app.clone(),
            &format!("/deliverables/{id}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(detail.contains("Cambio de alcance · El cliente sumo dos pantallas"));
    assert!(detail.contains("<s>15 ene"));
    let list =
        body_text(get_as(session.app.clone(), "/deliverables", &session.manager).await).await;
    assert!(list.contains("<s>15 ene"));
}

#[sqlx::test(migrations = "./migrations")]
async fn first_date_is_recorded_as_initial_without_a_reason(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(&pool, "Sin fecha", None, None, None).await;

    let response = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/dates"),
        &[("field", "committed"), ("new_date", "2027-02-10")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let row: (String, Option<String>, Option<String>) = sqlx::query_as(
        "select reason_category, old_date::text, reason_note from date_changes where deliverable_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, ("initial".to_string(), None, None));
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-02-10"));
}

#[sqlx::test(migrations = "./migrations")]
async fn creating_a_deliverable_records_its_initial_dates(pool: PgPool) {
    let session = setup(&pool).await;
    let response = post_form(
        session.app.clone(),
        "/deliverables",
        &[
            ("title", "Modulo de pagos"),
            ("pap_key", "PAP-42"),
            ("estimate_days", "4,5"),
            ("owner_id", &session.seeded.dev_a.to_string()),
            ("release_id", ""),
            ("status", "in_progress"),
            ("committed_date", "2027-03-10"),
            ("internal_date", "2027-03-05"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let id: i64 = sqlx::query_scalar("select id from deliverables where title = 'Modulo de pagos'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(change_count(&pool, id).await, 2);
    let initial: i64 = sqlx::query_scalar(
        "select count(*) from date_changes where deliverable_id = $1 and reason_category = 'initial' and old_date is null",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(initial, 2);

    let late = post_form(
        session.app.clone(),
        "/deliverables",
        &[
            ("title", "Fechas cruzadas"),
            ("pap_key", ""),
            ("estimate_days", ""),
            ("owner_id", ""),
            ("release_id", ""),
            ("status", "todo"),
            ("committed_date", "2027-03-10"),
            ("internal_date", "2027-03-11"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(late.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bad_pap = post_form(
        session.app.clone(),
        "/deliverables",
        &[
            ("title", "Mal PAP"),
            ("pap_key", "pap 1"),
            ("estimate_days", ""),
            ("owner_id", ""),
            ("release_id", ""),
            ("status", "todo"),
            ("committed_date", ""),
            ("internal_date", ""),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(bad_pap.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn dev_proposes_and_tl_approves_with_the_devs_reason(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(
        &pool,
        "API de clientes",
        Some(session.seeded.dev_a),
        Some("2027-01-15"),
        Some("2027-01-12"),
    )
    .await;

    let direct = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/dates"),
        &[
            ("field", "committed"),
            ("new_date", "2027-01-18"),
            ("reason_category", "bug"),
            ("reason_note", "x"),
        ],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(direct.status(), StatusCode::FORBIDDEN);

    let foreign = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &[
            ("field", "committed"),
            ("new_date", "2027-01-18"),
            ("reason_category", "bug"),
            ("reason_note", "x"),
        ],
        Some(&session.dev_b),
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

    let proposal = [
        ("field", "committed"),
        ("new_date", "2027-01-18"),
        ("reason_category", "external_dependency"),
        ("reason_note", "Espera el acceso del proveedor"),
    ];
    let proposed = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &proposal,
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(proposed.status(), StatusCode::SEE_OTHER);
    let duplicate = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &proposal,
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-15"));

    let inbox = body_text(get_as(session.app.clone(), "/date-requests", &session.tl).await).await;
    assert!(inbox.contains("API de clientes"));
    assert!(inbox.contains("<s>15 ene"));
    assert!(inbox.contains("Espera el acceso del proveedor"));

    let request_id: i64 = sqlx::query_scalar("select id from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    let approved = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/approve"),
        &[
            ("reason_category", "external_dependency"),
            ("reason_note", "Espera el acceso del proveedor"),
            ("internal_date", ""),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(approved.status(), StatusCode::SEE_OTHER);

    let change: (String, Option<String>, String, String) = sqlx::query_as(
        "select reason_category, reason_note, new_date::text, source from date_changes where deliverable_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        change,
        (
            "external_dependency".to_string(),
            Some("Espera el acceso del proveedor".to_string()),
            "2027-01-18".to_string(),
            "portal".to_string()
        )
    );
    let request: (String, Option<i64>) =
        sqlx::query_as("select status, date_change_id from date_change_requests where id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(request.0, "approved");
    assert!(request.1.is_some());
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-18"));

    let again = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/approve"),
        &[("reason_category", "bug"), ("reason_note", "x")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn approving_can_move_the_internal_date_in_the_same_transaction(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(
        &pool,
        "Pantallas",
        Some(session.seeded.dev_a),
        Some("2027-01-15"),
        Some("2027-01-12"),
    )
    .await;
    post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &[
            ("field", "committed"),
            ("new_date", "2027-01-08"),
            ("reason_category", "scope"),
            ("reason_note", "Se recorta el alcance"),
        ],
        Some(&session.dev_a),
    )
    .await;
    let request_id: i64 = sqlx::query_scalar("select id from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();

    let rejected = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/approve"),
        &[
            ("reason_category", "scope"),
            ("reason_note", "Se recorta el alcance"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-15"));
    let pending: String =
        sqlx::query_scalar("select status from date_change_requests where id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pending, "pending");

    let approved = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/approve"),
        &[
            ("reason_category", "scope"),
            ("reason_note", "Se recorta el alcance"),
            ("internal_date", "2027-01-06"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(approved.status(), StatusCode::SEE_OTHER);
    let dates: (String, String) = sqlx::query_as(
        "select committed_date::text, internal_date::text from deliverables where id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dates, ("2027-01-08".to_string(), "2027-01-06".to_string()));
    assert_eq!(change_count(&pool, id).await, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn dismissing_a_request_leaves_the_dates_alone(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert_deliverable(
        &pool,
        "Descartar",
        Some(session.seeded.dev_a),
        Some("2027-01-15"),
        None,
    )
    .await;
    post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &[
            ("field", "committed"),
            ("new_date", "2027-01-30"),
            ("reason_category", "estimation"),
            ("reason_note", "Estimacion corta"),
        ],
        Some(&session.dev_a),
    )
    .await;
    let request_id: i64 = sqlx::query_scalar("select id from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();

    let dismissed = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/dismiss"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(dismissed.status(), StatusCode::SEE_OTHER);
    let status: String = sqlx::query_scalar("select status from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "dismissed");
    assert_eq!(committed(&pool, id).await.as_deref(), Some("2027-01-15"));
    assert_eq!(change_count(&pool, id).await, 0);

    let again = post_form(
        session.app.clone(),
        &format!("/date-requests/{request_id}/dismiss"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn status_rules_follow_ownership_and_jira(pool: PgPool) {
    let session = setup(&pool).await;
    let own = insert_deliverable(&pool, "Propio", Some(session.seeded.dev_a), None, None).await;
    let other = insert_deliverable(&pool, "Ajeno", Some(session.seeded.dev_b), None, None).await;
    let linked: i64 = sqlx::query_scalar(
        "insert into deliverables (title, jira_key, owner_id) values ('Jira', 'DEV-1', $1) returning id",
    )
    .bind(session.seeded.dev_a)
    .fetch_one(&pool)
    .await
    .unwrap();

    let delivered = post_form(
        session.app.clone(),
        &format!("/deliverables/{own}/status"),
        &[("status", "delivered")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(delivered.status(), StatusCode::SEE_OTHER);
    let on: Option<String> =
        sqlx::query_scalar("select delivered_on::text from deliverables where id = $1")
            .bind(own)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(on.is_some());

    let reopened = post_form(
        session.app.clone(),
        &format!("/deliverables/{own}/status"),
        &[("status", "in_progress")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(reopened.status(), StatusCode::SEE_OTHER);

    for (path, cookie, status, expected) in [
        (own, &session.dev_a, "cancelled", StatusCode::FORBIDDEN),
        (other, &session.dev_a, "in_progress", StatusCode::FORBIDDEN),
        (linked, &session.dev_a, "in_progress", StatusCode::CONFLICT),
        (linked, &session.tl, "in_progress", StatusCode::CONFLICT),
        (own, &session.tl, "cancelled", StatusCode::SEE_OTHER),
    ] {
        let response = post_form(
            session.app.clone(),
            &format!("/deliverables/{path}/status"),
            &[("status", status)],
            Some(cookie),
        )
        .await;
        assert_eq!(response.status(), expected, "{path} {status}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn list_filters_and_returns_only_the_table_for_htmx(pool: PgPool) {
    let session = setup(&pool).await;
    insert_deliverable(&pool, "De Ana", Some(session.seeded.dev_a), None, None).await;
    insert_deliverable(&pool, "De Beto", Some(session.seeded.dev_b), None, None).await;

    let full = body_text(get_as(session.app.clone(), "/deliverables", &session.dev_a).await).await;
    assert!(full.contains("De Ana") && full.contains("De Beto"));
    assert!(full.contains("<h1>Entregables</h1>"));

    let path = format!("/deliverables?owner={}", session.seeded.dev_a);
    let filtered = body_text(get_as(session.app.clone(), &path, &session.manager).await).await;
    assert!(filtered.contains("De Ana"));
    assert!(!filtered.contains("De Beto"));

    let partial = common::send(
        session.app.clone(),
        axum::http::Request::get(&path)
            .header("cookie", &session.manager)
            .header("hx-request", "true")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    let partial = body_text(partial).await;
    assert!(partial.contains("De Ana"));
    assert!(!partial.contains("<h1>"));
    assert!(!partial.contains("<html"));

    let invalid = get_as(session.app.clone(), "/deliverables?status=zzz", &session.tl).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn releases_group_deliverables_and_lock_jira_versions(pool: PgPool) {
    let session = setup(&pool).await;
    let created = post_form(
        session.app.clone(),
        "/releases",
        &[("name", "Release 1.0"), ("target_date", "2027-02-01")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let release: i64 = sqlx::query_scalar("select id from releases where name = 'Release 1.0'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "insert into deliverables (title, release_id, pap_key) values ('En release', $1, 'PAP-7')",
    )
    .bind(release)
    .execute(&pool)
    .await
    .unwrap();
    let jira_release: i64 = sqlx::query_scalar(
        "insert into releases (name, jira_version_id) values ('De Jira', '10001') returning id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let detail = body_text(
        get_as(
            session.app.clone(),
            &format!("/releases/{release}"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(detail.contains("En release"));
    assert!(detail.contains("PAP-7"));
    let list = body_text(get_as(session.app.clone(), "/releases", &session.manager).await).await;
    assert!(list.contains("Release 1.0") && list.contains("De Jira"));

    let edit = post_form(
        session.app.clone(),
        &format!("/releases/{release}"),
        &[
            ("name", "Release 1.1"),
            ("target_date", "2027-02-15"),
            ("released_at", ""),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(edit.status(), StatusCode::SEE_OTHER);
    let locked = post_form(
        session.app.clone(),
        &format!("/releases/{jira_release}"),
        &[("name", "Otro"), ("target_date", ""), ("released_at", "")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(locked.status(), StatusCode::CONFLICT);
}
