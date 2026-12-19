mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, login, post_form};
use sqlx::PgPool;

struct World {
    app: Router,
    tl: String,
    dev_a: String,
    seeded: Seeded,
    mine: i64,
    theirs: i64,
    release: i64,
}

async fn create_deliverable(
    app: &Router,
    tl: &str,
    title: &str,
    key: &str,
    owner: i64,
    release: i64,
    dates: (&str, &str),
) {
    let owner = owner.to_string();
    let release = release.to_string();
    let response = post_form(
        app.clone(),
        "/deliverables",
        &[
            ("title", title),
            ("jira_key", key),
            ("owner_id", &owner),
            ("release_id", &release),
            ("status", "todo"),
            ("committed_date", dates.0),
            ("internal_date", dates.1),
        ],
        Some(tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
}

async fn world(pool: &PgPool) -> World {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    let dev_a = login(app.clone(), "dev.a@test.local", PASSWORD).await;
    let release: i64 = sqlx::query_scalar("insert into releases (name) values ('R1') returning id")
        .fetch_one(pool)
        .await
        .unwrap();
    create_deliverable(
        &app,
        &tl,
        "De Ana",
        "DEV-21",
        seeded.dev_a,
        release,
        ("2027-01-15", "2027-01-12"),
    )
    .await;
    create_deliverable(
        &app,
        &tl,
        "De Beto",
        "DEV-22",
        seeded.dev_b,
        release,
        ("2027-01-16", "2027-01-13"),
    )
    .await;
    let mine: i64 = sqlx::query_scalar("select id from deliverables where title = 'De Ana'")
        .fetch_one(pool)
        .await
        .unwrap();
    let theirs: i64 = sqlx::query_scalar("select id from deliverables where title = 'De Beto'")
        .fetch_one(pool)
        .await
        .unwrap();
    World {
        app,
        tl,
        dev_a,
        seeded,
        mine,
        theirs,
        release,
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn calendar_shows_a_dev_only_internal_dates_own_absences_and_own_country_holidays(
    pool: PgPool,
) {
    let w = world(&pool).await;
    sqlx::query("insert into countries (code, name) values ('SV', 'El Salvador')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "insert into holidays (country_code, day, name) values
            ('GT', '2027-01-06', 'Dia de Reyes'), ('SV', '2027-01-07', 'Fiesta de El Salvador')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, decided_by, decided_at)
         select u, t.id, 'day', '2027-01-18', '2027-01-18', 'approved', $3, now()
         from absence_types t, unnest(array[$1, $2]) as u where t.code = 'vacation'",
    )
    .bind(w.seeded.dev_a)
    .bind(w.seeded.dev_b)
    .bind(w.seeded.tl)
    .execute(&pool)
    .await
    .unwrap();

    let page = body_text(get_as(w.app.clone(), "/?month=2027-01", &w.dev_a).await).await;
    assert!(page.contains("Interna · DEV-21"));
    assert!(!page.contains("DEV-22"));
    assert!(!page.contains("Vence") && !page.contains("Vencimientos"));
    assert!(page.contains("Dia de Reyes"));
    assert!(!page.contains("Fiesta de El Salvador"));
    assert!(page.contains("title=\"Ana Dev · Vacaciones\""));
    assert!(!page.contains("Beto Dev"));

    let panel =
        body_text(get_as(w.app.clone(), "/calendar/day?date=2027-01-18", &w.dev_a).await).await;
    assert!(panel.contains("Ana Dev") && !panel.contains("Beto Dev"));
    let committed_day =
        body_text(get_as(w.app.clone(), "/calendar/day?date=2027-01-15", &w.dev_a).await).await;
    assert!(!committed_day.contains("De Ana"));

    let tl = body_text(get_as(w.app.clone(), "/?month=2027-01", &w.tl).await).await;
    assert!(tl.contains("Vence · DEV-21") && tl.contains("Vence · DEV-22"));
    assert!(tl.contains("Beto Dev") && tl.contains("Fiesta de El Salvador"));
}

#[sqlx::test(migrations = "./migrations")]
async fn deliverable_views_hide_other_peoples_work_and_the_committed_date_from_a_dev(pool: PgPool) {
    let w = world(&pool).await;

    let list = body_text(get_as(w.app.clone(), "/deliverables", &w.dev_a).await).await;
    assert!(list.contains("De Ana") && !list.contains("De Beto"));
    assert!(!list.contains("Comprometida") && !list.contains("name=\"owner\""));
    let forced = body_text(
        get_as(
            w.app.clone(),
            &format!("/deliverables?owner={}", w.seeded.dev_b),
            &w.dev_a,
        )
        .await,
    )
    .await;
    assert!(forced.contains("De Ana") && !forced.contains("De Beto"));
    let tl_list = body_text(get_as(w.app.clone(), "/deliverables", &w.tl).await).await;
    assert!(tl_list.contains("De Beto") && tl_list.contains("Comprometida"));

    let own = body_text(
        get_as(
            w.app.clone(),
            &format!("/deliverables/{}", w.mine),
            &w.dev_a,
        )
        .await,
    )
    .await;
    assert!(own.contains("De Ana") && own.contains("Fecha interna"));
    assert!(!own.contains("Fecha comprometida"));
    let tl_detail =
        body_text(get_as(w.app.clone(), &format!("/deliverables/{}", w.mine), &w.tl).await).await;
    assert!(tl_detail.contains("Fecha comprometida"));

    for path in [
        format!("/deliverables/{}", w.theirs),
        format!("/deliverables/{}/status", w.theirs),
        format!("/deliverables/{}/date-requests", w.theirs),
    ] {
        let response = get_as(w.app.clone(), &path, &w.dev_a).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn release_views_only_count_and_list_the_devs_own_deliverables(pool: PgPool) {
    let w = world(&pool).await;

    let detail =
        body_text(get_as(w.app.clone(), &format!("/releases/{}", w.release), &w.dev_a).await).await;
    assert!(detail.contains("De Ana") && !detail.contains("De Beto"));
    assert!(!detail.contains("Comprometida"));
    let tl_detail =
        body_text(get_as(w.app.clone(), &format!("/releases/{}", w.release), &w.tl).await).await;
    assert!(tl_detail.contains("De Beto") && tl_detail.contains("Comprometida"));

    let list = body_text(get_as(w.app.clone(), "/releases", &w.dev_a).await).await;
    assert!(list.contains("data-label=\"Entregables\">1</td>"));
    let tl_list = body_text(get_as(w.app.clone(), "/releases", &w.tl).await).await;
    assert!(tl_list.contains("data-label=\"Entregables\">2</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_dev_gets_404_for_someone_elses_absence(pool: PgPool) {
    let w = world(&pool).await;
    let absence: i64 = sqlx::query_scalar(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date)
         select $1, id, 'day', '2027-02-01', '2027-02-01' from absence_types where code = 'vacation'
         returning id",
    )
    .bind(w.seeded.dev_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    for path in [
        format!("/absences/{absence}/edit"),
        format!("/absences/{absence}/delete"),
    ] {
        let response = get_as(w.app.clone(), &path, &w.dev_a).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let tl = get_as(w.app.clone(), &format!("/absences/{absence}/edit"), &w.tl).await;
    assert_eq!(tl.status(), StatusCode::OK);
}
