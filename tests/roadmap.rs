mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, body_text, get_as, header, htmx_get, htmx_post, login, post_form};
use portal_equipo::roadmap;
use sqlx::PgPool;
use time::macros::date;

struct Session {
    app: Router,
    tl: String,
    manager: String,
    dev: String,
}

async fn setup(pool: &PgPool) -> Session {
    common::seed_users(pool).await;
    common::seed_milestones(pool).await;
    let app = common::test_app(pool.clone()).await;
    Session {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        app,
    }
}

async fn milestone(pool: &PgPool, epic: &str) -> i64 {
    sqlx::query_scalar("select id from milestones where epic_code = $1")
        .bind(epic)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn link(pool: &PgPool, title: &str, milestone: i64, status: &str, committed: &str) -> i64 {
    sqlx::query_scalar(
        "insert into deliverables (title, milestone_id, status, committed_date, delivered_on)
         values ($1, $2, $3, $4::date, case when $3 = 'delivered' then $4::date end)
         returning id",
    )
    .bind(title)
    .bind(milestone)
    .bind(status)
    .bind(committed)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn the_roadmap_fixture_loads_fourteen_milestones(pool: PgPool) {
    common::seed_milestones(&pool).await;
    let total: i64 = sqlx::query_scalar("select count(*) from milestones")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 14);
    let (dev_end, previous): (time::Date, Option<time::Date>) = sqlx::query_as(
        "select dev_end_date, previous_dev_end_date from milestones where epic_code = 'F2026-250'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dev_end, date!(2027 - 01 - 16));
    assert_eq!(previous, Some(date!(2026 - 12 - 14)));
    let products: i64 = sqlx::query_scalar("select count(distinct product) from milestones")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(products, 5);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_freshly_migrated_database_starts_empty_except_for_the_bootstrap_user(pool: PgPool) {
    let mut config = common::test_config();
    config.bootstrap_tl = Some(portal_equipo::config::BootstrapTl {
        email: "tl@example.com".to_string(),
        name: "TL".to_string(),
        password: "Temporal-2026-x".to_string(),
    });
    portal_equipo::auth::bootstrap_tl(&pool, &config)
        .await
        .unwrap();
    let counts: (i64, i64, i64) = sqlx::query_as(
        "select (select count(*) from milestones), (select count(*) from deliverables),
                (select count(*) from users)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 1));
}

#[sqlx::test(migrations = "./migrations")]
async fn plan_against_real_comes_from_the_linked_deliverables(pool: PgPool) {
    common::seed_users(&pool).await;
    common::seed_milestones(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    link(&pool, "Listo", id, "delivered", "2027-01-10").await;
    let open = link(&pool, "Abierto", id, "in_progress", "2027-01-18").await;
    link(&pool, "Cancelado", id, "cancelled", "2027-03-01").await;

    let rows = roadmap::records(&pool).await.unwrap();
    let found = rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(found.total, 2);
    assert_eq!(found.delivered, 1);
    assert_eq!(found.latest_open_committed, Some(date!(2027 - 01 - 18)));
    assert_eq!(found.actual_dev_end, None);

    sqlx::query(
        "update deliverables set status = 'delivered', delivered_on = '2027-01-20' where id = $1",
    )
    .bind(open)
    .execute(&pool)
    .await
    .unwrap();
    let rows = roadmap::records(&pool).await.unwrap();
    let found = rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(found.latest_open_committed, None);
    assert_eq!(found.actual_dev_end, Some(date!(2027 - 01 - 20)));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_page_groups_by_product_and_draws_one_timeline_each(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-299").await;
    link(&pool, "Tarde", id, "todo", "2027-02-03").await;
    let page = body_text(get_as(session.app.clone(), "/roadmap", &session.tl).await).await;
    for product in [
        "Producto Claro",
        "Producto de Pago",
        "Expansión",
        "YAYO: Flujo de on-boarding digital",
    ] {
        assert!(page.contains(&format!("<h2>{product}</h2>")), "{product}");
    }
    assert_eq!(page.matches("<svg class=\"gantt\"").count(), 5);
    assert!(page.contains("g-today"));
    assert!(page.contains("Se pasa"));
    assert!(page.contains("Externo"));
    assert!(page.contains("Aproximada"));
    assert!(page.contains("<s>14 dic</s>"));
    assert!(page.contains("<table class=\"table stacked\">"));
    assert!(page.contains("href=\"/roadmap/milestones/new\""));
    assert!(
        page.find("<h2>Producto Claro</h2>").unwrap() < page.find("<h2>Expansión</h2>").unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn developers_never_see_the_roadmap(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    for path in [
        "/roadmap".to_string(),
        format!("/roadmap/milestones/{id}"),
        "/roadmap/milestones/new".to_string(),
        format!("/roadmap/milestones/{id}/edit"),
        format!("/roadmap/milestones/{id}/delete"),
    ] {
        let response = get_as(session.app.clone(), &path, &session.dev).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let write = post_form(
        session.app.clone(),
        "/roadmap/milestones",
        &[
            ("product", "X"),
            ("title", "Y"),
            ("progress", "in_progress"),
        ],
        Some(&session.dev),
    )
    .await;
    assert_eq!(write.status(), StatusCode::NOT_FOUND);
    let home = body_text(get_as(session.app.clone(), "/", &session.dev).await).await;
    assert!(!home.contains("href=\"/roadmap\""));
    let tl_home = body_text(get_as(session.app.clone(), "/", &session.tl).await).await;
    assert!(tl_home.contains("href=\"/roadmap\""));
    let manager_home = body_text(get_as(session.app.clone(), "/", &session.manager).await).await;
    assert!(manager_home.contains("href=\"/roadmap\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_manager_reads_the_roadmap_without_editing_it(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    let page = body_text(get_as(session.app.clone(), "/roadmap", &session.manager).await).await;
    assert!(page.contains("<h2>Producto Claro</h2>"));
    assert!(!page.contains("/roadmap/milestones/new"));
    assert!(!page.contains("/edit\""));
    let detail = get_as(
        session.app.clone(),
        &format!("/roadmap/milestones/{id}"),
        &session.manager,
    )
    .await;
    assert_eq!(detail.status(), StatusCode::OK);
    let create = post_form(
        session.app.clone(),
        "/roadmap/milestones",
        &[
            ("product", "X"),
            ("title", "Y"),
            ("progress", "in_progress"),
        ],
        Some(&session.manager),
    )
    .await;
    assert_eq!(create.status(), StatusCode::FORBIDDEN);
    let edit = get_as(
        session.app.clone(),
        &format!("/roadmap/milestones/{id}/edit"),
        &session.manager,
    )
    .await;
    assert_eq!(edit.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn milestones_are_created_in_a_dialog_with_inline_errors(pool: PgPool) {
    let session = setup(&pool).await;
    let form = htmx_get(session.app.clone(), "/roadmap/milestones/new", &session.tl).await;
    assert_eq!(form.status(), StatusCode::OK);
    let form = body_text(form).await;
    assert!(form.contains("<form method=\"post\" action=\"/roadmap/milestones\""));
    assert!(form.contains("<datalist id=\"products\">"));
    assert!(!form.contains("<html"));

    let invalid = htmx_post(
        session.app.clone(),
        "/roadmap/milestones",
        &[
            ("product", ""),
            ("title", "Hito nuevo"),
            ("start_date", "2027-05-10"),
            ("dev_end_date", "2027-05-01"),
            ("progress", "in_progress"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(invalid).await;
    assert!(body.contains("id=\"e-product\""));
    assert!(body.contains("id=\"e-dev_end_date\""));

    let created = htmx_post(
        session.app.clone(),
        "/roadmap/milestones",
        &[
            ("product", "Producto de Pago"),
            ("title", "Hito nuevo"),
            ("epic_code", "F2027-1"),
            ("start_date", "2027-05-01"),
            ("dev_end_date", "2027-05-20"),
            ("qa_end_date", "2027-05-30"),
            ("progress", "not_started"),
            ("approximate", "on"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    assert!(
        header(&created, "hx-trigger")
            .unwrap()
            .contains("Hito creado")
    );
    let total: i64 = sqlx::query_scalar("select count(*) from milestones")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 15);
}

#[sqlx::test(migrations = "./migrations")]
async fn moving_the_development_end_keeps_the_previous_date_struck_through(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-289").await;
    let path = format!("/roadmap/milestones/{id}");
    let fields = |dev_end: &'static str| {
        [
            ("product", "Producto Claro"),
            ("title", "[ENTREGA] Cobro y conciliación"),
            ("epic_code", "F2026-289"),
            ("start_date", "2027-02-01"),
            ("dev_end_date", dev_end),
            ("qa_end_date", "2027-03-20"),
            ("progress", "not_started"),
            ("approximate", "on"),
        ]
    };
    let first = htmx_post(
        session.app.clone(),
        &path,
        &fields("2027-03-01"),
        &session.tl,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let previous: Option<time::Date> =
        sqlx::query_scalar("select previous_dev_end_date from milestones where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(previous, None);

    let moved = htmx_post(
        session.app.clone(),
        &path,
        &fields("2027-03-15"),
        &session.tl,
    )
    .await;
    assert_eq!(moved.status(), StatusCode::OK);
    let (dev_end, previous): (time::Date, Option<time::Date>) =
        sqlx::query_as("select dev_end_date, previous_dev_end_date from milestones where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(dev_end, date!(2027 - 03 - 15));
    assert_eq!(previous, Some(date!(2027 - 03 - 01)));
    let detail = body_text(get_as(session.app.clone(), &path, &session.tl).await).await;
    assert!(detail.contains("<s>1 mar 2027</s> 15 mar 2027"));
}

#[sqlx::test(migrations = "./migrations")]
async fn only_milestones_without_deliverables_can_be_deleted(pool: PgPool) {
    let session = setup(&pool).await;
    let used = milestone(&pool, "F2026-250").await;
    link(&pool, "Enlazado", used, "todo", "2027-01-10").await;

    let dialog = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/roadmap/milestones/{used}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(dialog.contains("no se puede eliminar"));
    assert!(dialog.contains("Tiene 1 entregables enlazados"));
    assert!(!dialog.contains("btn is-danger"));
    let blocked = htmx_post(
        session.app.clone(),
        &format!("/roadmap/milestones/{used}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);

    let free = milestone(&pool, "F2026-289").await;
    let confirm = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/roadmap/milestones/{free}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(confirm.contains("btn is-danger"));
    let removed = htmx_post(
        session.app.clone(),
        &format!("/roadmap/milestones/{free}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert!(
        header(&removed, "hx-trigger")
            .unwrap()
            .contains("Hito eliminado")
    );
    let total: i64 = sqlx::query_scalar("select count(*) from milestones")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 13);
}

#[sqlx::test(migrations = "./migrations")]
async fn deliverables_pick_a_milestone_and_filter_by_it(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    let id_text = id.to_string();

    let form =
        body_text(htmx_get(session.app.clone(), "/deliverables/new", &session.tl).await).await;
    assert!(form.contains("name=\"milestone_id\""));
    assert!(form.contains("Hito del roadmap"));

    let created = htmx_post(
        session.app.clone(),
        "/deliverables",
        &[
            ("title", "Con hito"),
            ("milestone_id", &id_text),
            ("status", "todo"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    htmx_post(
        session.app.clone(),
        "/deliverables",
        &[("title", "Sin hito"), ("status", "todo")],
        &session.tl,
    )
    .await;

    let all = body_text(get_as(session.app.clone(), "/deliverables", &session.tl).await).await;
    assert!(all.contains("Con hito") && all.contains("Sin hito"));
    assert!(all.contains("name=\"milestone\""));
    let filtered = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables?milestone={id}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(filtered.contains("Con hito"));
    assert!(!filtered.contains("Sin hito"));

    let deliverable: i64 =
        sqlx::query_scalar("select id from deliverables where title = 'Con hito'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let detail = body_text(
        get_as(
            session.app.clone(),
            &format!("/deliverables/{deliverable}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(detail.contains(&format!("href=\"/roadmap/milestones/{id}\"")));
    let milestone_page = body_text(
        get_as(
            session.app.clone(),
            &format!("/roadmap/milestones/{id}"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(milestone_page.contains("Con hito"));
    assert!(!milestone_page.contains("Sin hito"));
}

#[sqlx::test(migrations = "./migrations")]
async fn developers_do_not_get_the_milestone_filter_or_link(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    let owner: i64 = sqlx::query_scalar("select id from users where email = 'dev.a@test.local'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let deliverable: i64 = sqlx::query_scalar(
        "insert into deliverables (title, owner_id, milestone_id) values ('Mío', $1, $2) returning id",
    )
    .bind(owner)
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let list = body_text(get_as(session.app.clone(), "/deliverables", &session.dev).await).await;
    assert!(list.contains("Mío"));
    assert!(!list.contains("name=\"milestone\""));
    let detail = body_text(
        get_as(
            session.app.clone(),
            &format!("/deliverables/{deliverable}"),
            &session.dev,
        )
        .await,
    )
    .await;
    assert!(!detail.contains("/roadmap"));
}

#[sqlx::test(migrations = "./migrations")]
async fn roadmap_tables_label_every_cell_for_the_stacked_layout(pool: PgPool) {
    let session = setup(&pool).await;
    let id = milestone(&pool, "F2026-250").await;
    link(&pool, "Enlazado", id, "todo", "2027-01-10").await;
    for path in ["/roadmap".to_string(), format!("/roadmap/milestones/{id}")] {
        let page = body_text(get_as(session.app.clone(), &path, &session.tl).await).await;
        let unlabeled = page
            .split("<td")
            .skip(1)
            .filter(|cell| {
                let tag = cell.split('>').next().unwrap_or_default();
                !tag.contains("data-label=") && !tag.contains("class=\"acts\"")
            })
            .count();
        assert_eq!(unlabeled, 0, "{path}");
    }
}
