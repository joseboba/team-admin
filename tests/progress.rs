mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, header, htmx_get, htmx_post, login, post_form};
use portal_equipo::deliverables::{DateField, Reason, apply_date_change};
use sqlx::PgPool;

struct Session {
    app: Router,
    seeded: Seeded,
    tl: String,
    manager: String,
    dev_a: String,
}

async fn setup(pool: &PgPool) -> Session {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    Session {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        app,
        seeded,
    }
}

async fn insert(pool: &PgPool, title: &str, owner: Option<i64>, milestone: Option<i64>) -> i64 {
    sqlx::query_scalar(
        "insert into deliverables (title, owner_id, milestone_id) values ($1, $2, $3) returning id",
    )
    .bind(title)
    .bind(owner)
    .bind(milestone)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn progress_of(pool: &PgPool, id: i64) -> i16 {
    sqlx::query_scalar("select progress from deliverables where id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn the_tl_sets_progress_from_the_edit_dialog_and_the_quick_endpoint(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert(&pool, "Modulo", Some(session.seeded.dev_a), None).await;

    let dialog = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/edit"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(dialog.contains("name=\"progress\""));
    assert!(dialog.contains("Avance %"));

    let edited = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}"),
        &[("title", "Modulo"), ("progress", "45")],
        &session.tl,
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    assert!(
        header(&edited, "hx-trigger")
            .unwrap()
            .contains("portal:saved")
    );
    assert_eq!(progress_of(&pool, id).await, 45);

    let quick_dialog = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/progress"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(quick_dialog.contains("value=\"45\""));

    let quick = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/progress"),
        &[("progress", "70")],
        &session.tl,
    )
    .await;
    assert_eq!(quick.status(), StatusCode::OK);
    assert_eq!(header(&quick, "hx-reswap").as_deref(), Some("none"));
    assert!(
        header(&quick, "hx-trigger")
            .unwrap()
            .contains("Avance actualizado")
    );
    assert_eq!(progress_of(&pool, id).await, 70);

    let changes: i64 = sqlx::query_scalar("select count(*) from date_changes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(changes, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn progress_outside_zero_to_one_hundred_is_rejected(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert(&pool, "Modulo", None, None).await;

    for value in ["150", "-1", "abc", "", "12.5"] {
        let quick = htmx_post(
            session.app.clone(),
            &format!("/deliverables/{id}/progress"),
            &[("progress", value)],
            &session.tl,
        )
        .await;
        assert_eq!(quick.status(), StatusCode::UNPROCESSABLE_ENTITY, "{value}");
        let body = body_text(quick).await;
        assert!(body.contains("entero entre 0 y 100"), "{value}");
    }
    let edit = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}"),
        &[("title", "Modulo"), ("progress", "150")],
        &session.tl,
    )
    .await;
    assert_eq!(edit.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(edit).await.contains("id=\"e-progress\""));
    assert_eq!(progress_of(&pool, id).await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn developers_update_only_their_own_progress_and_managers_never(pool: PgPool) {
    let session = setup(&pool).await;
    let own = insert(&pool, "Mio", Some(session.seeded.dev_a), None).await;
    let other = insert(&pool, "Ajeno", Some(session.seeded.dev_b), None).await;

    let allowed = post_form(
        session.app.clone(),
        &format!("/deliverables/{own}/progress"),
        &[("progress", "30")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(allowed.status(), StatusCode::SEE_OTHER);
    assert_eq!(progress_of(&pool, own).await, 30);

    let foreign_form = get_as(
        session.app.clone(),
        &format!("/deliverables/{other}/progress"),
        &session.dev_a,
    )
    .await;
    assert_eq!(foreign_form.status(), StatusCode::NOT_FOUND);
    let foreign = post_form(
        session.app.clone(),
        &format!("/deliverables/{other}/progress"),
        &[("progress", "30")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
    assert_eq!(progress_of(&pool, other).await, 0);

    let by_manager = post_form(
        session.app.clone(),
        &format!("/deliverables/{own}/progress"),
        &[("progress", "90")],
        Some(&session.manager),
    )
    .await;
    assert_eq!(by_manager.status(), StatusCode::FORBIDDEN);
    assert_eq!(progress_of(&pool, own).await, 30);

    let edit = post_form(
        session.app.clone(),
        &format!("/deliverables/{own}"),
        &[("title", "Mio"), ("progress", "90")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(edit.status(), StatusCode::FORBIDDEN);
    assert_eq!(progress_of(&pool, own).await, 30);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_list_offers_the_quick_control_only_to_those_who_can_use_it(pool: PgPool) {
    let session = setup(&pool).await;
    let own = insert(&pool, "Mio", Some(session.seeded.dev_a), None).await;
    sqlx::query("update deliverables set progress = 45 where id = $1")
        .bind(own)
        .execute(&pool)
        .await
        .unwrap();
    let link = format!("href=\"/deliverables/{own}/progress\"");

    for cookie in [&session.tl, &session.dev_a] {
        let page = body_text(get_as(session.app.clone(), "/deliverables", cookie).await).await;
        assert!(page.contains("data-label=\"Avance\""));
        assert!(page.contains("45 %"));
        assert!(page.contains(&link));
    }
    let manager =
        body_text(get_as(session.app.clone(), "/deliverables", &session.manager).await).await;
    assert!(manager.contains("45 %"));
    assert!(!manager.contains(&link));

    let detail = body_text(
        get_as(
            session.app.clone(),
            &format!("/deliverables/{own}"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(detail.contains("Cambiar avance"));
}

#[sqlx::test(migrations = "./migrations")]
async fn delivering_a_deliverable_completes_its_progress(pool: PgPool) {
    let session = setup(&pool).await;
    let id = insert(&pool, "Modulo", Some(session.seeded.dev_a), None).await;
    post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/progress"),
        &[("progress", "40")],
        Some(&session.tl),
    )
    .await;

    let delivered = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/status"),
        &[("status", "delivered")],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(delivered.status(), StatusCode::SEE_OTHER);
    assert_eq!(progress_of(&pool, id).await, 100);

    let locked = post_form(
        session.app.clone(),
        &format!("/deliverables/{id}/progress"),
        &[("progress", "10")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(locked.status(), StatusCode::CONFLICT);
    assert_eq!(progress_of(&pool, id).await, 100);

    let created: i64 = sqlx::query_scalar(
        "insert into deliverables (title, status, delivered_on, progress)
         values ('Ya listo', 'delivered', current_date, 20) returning id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(progress_of(&pool, created).await, 100);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_milestone_averages_the_progress_of_its_open_and_delivered_deliverables(pool: PgPool) {
    let session = setup(&pool).await;
    let milestone: i64 = sqlx::query_scalar(
        "insert into milestones (product, title, progress, start_date, dev_end_date)
         values ('P', 'Hito', 'in_progress', '2030-01-01', '2030-12-31') returning id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let first = insert(&pool, "Uno", None, Some(milestone)).await;
    let second = insert(&pool, "Dos", None, Some(milestone)).await;
    let cancelled = insert(&pool, "Tres", None, Some(milestone)).await;
    let delivered = insert(&pool, "Cuatro", None, Some(milestone)).await;
    sqlx::query("update deliverables set progress = 20 where id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("update deliverables set progress = 60 where id = $1")
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("update deliverables set status = 'cancelled', progress = 90 where id = $1")
        .bind(cancelled)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "update deliverables set status = 'delivered', delivered_on = current_date where id = $1",
    )
    .bind(delivered)
    .execute(&pool)
    .await
    .unwrap();

    let found = portal_equipo::roadmap::records(&pool).await.unwrap();
    let record = found.iter().find(|row| row.id == milestone).unwrap();
    assert_eq!(record.total, 3);
    assert!((record.average_progress - 60.0).abs() < 0.001);

    let page = body_text(
        get_as(
            session.app.clone(),
            &format!("/roadmap/milestones/{milestone}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(page.contains("data-label=\"Avance\""));
    assert!(page.contains("60 %"));
    let index = body_text(get_as(session.app.clone(), "/roadmap", &session.tl).await).await;
    assert!(index.contains("60 % · 1 de 3 entregados"));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_milestone_is_at_risk_when_an_open_internal_date_has_passed(pool: PgPool) {
    let session = setup(&pool).await;
    let milestone: i64 = sqlx::query_scalar(
        "insert into milestones (product, title, progress, start_date, dev_end_date)
         values ('P', 'Hito', 'in_progress', current_date - 1, current_date + 400) returning id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let id = insert(&pool, "Uno", None, Some(milestone)).await;
    sqlx::query("update deliverables set progress = 50 where id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let yesterday = time::OffsetDateTime::now_utc().date() - time::Duration::days(2);
    let mut tx = pool.begin().await.unwrap();
    apply_date_change(
        &mut tx,
        id,
        DateField::Internal,
        yesterday,
        Reason::Initial,
        session.seeded.tl,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let page = body_text(
        get_as(
            session.app.clone(),
            &format!("/roadmap/milestones/{milestone}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(page.contains("En riesgo"));
    assert!(page.contains("la fecha interna de un entregable ya pasó"));
}
