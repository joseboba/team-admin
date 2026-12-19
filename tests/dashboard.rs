mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, htmx_get, login};
use sqlx::PgPool;

struct World {
    app: Router,
    tl: String,
    manager: String,
    dev_a: String,
    seeded: Seeded,
}

async fn world(pool: &PgPool) -> World {
    let seeded = common::seed_users(pool).await;
    sqlx::query(
        "insert into deliverables (title, owner_id, estimate_days, committed_date, internal_date, delivered_on, status)
         values ('Mía a tiempo', $1, 4, '2026-11-12', '2026-11-10', '2026-11-10', 'delivered'),
                ('Suya tarde', $2, 3, '2026-11-12', '2026-11-09', '2026-11-16', 'delivered')",
    )
    .bind(seeded.dev_a)
    .bind(seeded.dev_b)
    .execute(pool)
    .await
    .unwrap();
    let app = common::test_app(pool.clone()).await;
    World {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        app,
        seeded,
    }
}

async fn page(world: &World, path: &str, cookie: &str) -> String {
    let response = get_as(world.app.clone(), path, cookie).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    body_text(response).await
}

#[sqlx::test(migrations = "./migrations")]
async fn team_and_manager_see_the_whole_dashboard(pool: PgPool) {
    let world = world(&pool).await;
    for cookie in [&world.tl, &world.manager] {
        let html = page(&world, "/dashboard?month=2026-11", cookie).await;
        assert!(html.contains("Dashboard del equipo"));
        assert!(html.contains("Noviembre 2026"));
        assert!(html.contains("Entregado en la fecha comprometida"));
        assert!(html.contains("50 %"));
        assert!(html.contains("1 de 2 entregables"));
        assert!(html.contains("Cumplimiento por mes"));
        assert!(html.contains("Roadmap: próximos hitos"));
        assert!(html.contains("Por qué cambiaron las fechas"));
        assert!(html.contains("Capacidad del equipo"));
        assert!(html.contains("Por persona"));
        assert!(html.contains("Ana Dev") && html.contains("Beto Dev"));
        assert!(html.contains("data-tip-title="));
        assert!(html.contains("data-table-toggle"));
        assert!(html.contains("<table class=\"data\""));
        assert!(!html.contains("style="));
        assert!(html.contains("<div class=\"tip\" id=\"tip\""));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn developers_only_get_their_own_summary(pool: PgPool) {
    let world = world(&pool).await;
    let html = page(&world, "/dashboard?month=2026-11", &world.dev_a).await;
    assert!(html.contains("Mi resumen"));
    assert!(html.contains("Entregado en la fecha interna"));
    assert!(html.contains("Desvío contra la fecha interna"));
    assert!(html.contains("Tu rendimiento por mes"));
    assert!(html.contains("Mis ausencias"));
    assert!(html.contains("Vacaciones"));
    for hidden in [
        "Beto Dev",
        "Por persona",
        "omprometida",
        "Roadmap",
        "Capacidad del equipo",
        "Promedio del equipo",
    ] {
        assert!(!html.contains(hidden), "{hidden}");
    }
    assert!(!html.contains("href=\"/roadmap\""));
    assert!(html.contains("href=\"/dashboard\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_person_fragment_is_for_tl_and_manager_only(pool: PgPool) {
    let world = world(&pool).await;
    let path = format!("/dashboard/people/{}?month=2026-11", world.seeded.dev_b);
    for cookie in [&world.tl, &world.manager] {
        let response = htmx_get(world.app.clone(), &path, cookie).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body_text(response).await;
        assert!(html.contains("<section class=\"card detail\" id=\"person-detail\">"));
        assert!(html.contains("Beto Dev"));
        assert!(!html.contains("Ana Dev"));
    }
    let denied = htmx_get(world.app.clone(), &path, &world.dev_a).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let unknown = htmx_get(
        world.app.clone(),
        "/dashboard/people/999999?month=2026-11",
        &world.tl,
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let tl_as_person = format!("/dashboard/people/{}?month=2026-11", world.seeded.tl);
    let response = htmx_get(world.app.clone(), &tl_as_person, &world.tl).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_month_parameter_drives_the_period_and_the_arrows(pool: PgPool) {
    let world = world(&pool).await;
    let html = page(&world, "/dashboard?month=2026-11", &world.tl).await;
    assert!(html.contains("href=\"/dashboard?month=2026-10\""));
    assert!(html.contains("href=\"/dashboard?month=2026-12\""));
    assert!(html.contains("aria-label=\"Mes anterior\""));
    assert!(html.contains("aria-label=\"Mes siguiente\""));
    let january = page(&world, "/dashboard?month=2027-01", &world.tl).await;
    assert!(january.contains("href=\"/dashboard?month=2026-12\""));
    assert!(january.contains("Enero 2027"));
    let current = page(&world, "/dashboard", &world.tl).await;
    let today: time::Date = sqlx::query_scalar("select current_date")
        .fetch_one(&pool)
        .await
        .unwrap();
    let previous = portal_equipo::metrics::shift_month(today.replace_day(1).unwrap(), -1);
    let key = format!("{:04}-{:02}", previous.year(), u8::from(previous.month()));
    assert!(current.contains(&format!("month={key}")));
    let invalid = get_as(world.app.clone(), "/dashboard?month=hola", &world.tl).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_month_without_data_explains_itself(pool: PgPool) {
    let world = world(&pool).await;
    let html = page(&world, "/dashboard?month=2026-03", &world.tl).await;
    assert!(html.contains("Sin datos"));
    assert!(html.contains("Sin entregables con vencimiento en marzo"));
    assert!(html.contains("Ninguna fecha comprometida cambió este mes."));
    assert!(html.contains("Ningún mes de esta serie tiene entregables con vencimiento."));
    let dev = page(&world, "/dashboard?month=2026-03", &world.dev_a).await;
    assert!(dev.contains("Sin entregables con vencimiento en marzo"));
}

#[sqlx::test(migrations = "./migrations")]
async fn every_role_gets_the_dashboard_in_the_menu(pool: PgPool) {
    let world = world(&pool).await;
    for cookie in [&world.tl, &world.manager, &world.dev_a] {
        let html = page(&world, "/", cookie).await;
        assert!(html.contains("<span class=\"label\">Dashboard</span>"));
    }
}
