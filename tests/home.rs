mod common;

use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use common::{PASSWORD, Seeded, body_text, get, get_as, login};
use sqlx::PgPool;

async fn insert_approved(pool: &PgPool, user: i64, start: &str, end: &str, note: &str) {
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, note,
            decided_by, decided_at)
         select $1, t.id, t.unit, $2::date, $3::date, 'approved', $4,
            (select id from users where role = 'tl'), now()
         from absence_types t where t.code = 'vacation'",
    )
    .bind(user)
    .bind(start)
    .bind(end)
    .bind(note)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_pending(pool: &PgPool, user: i64, day: &str) {
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date)
         select $1, t.id, t.unit, $2::date, $2::date from absence_types t where t.code = 'permission'",
    )
    .bind(user)
    .bind(day)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_holiday(pool: &PgPool, day: &str, name: &str) {
    sqlx::query("insert into holidays (country_code, day, name) values ('GT', $1::date, $2)")
        .bind(day)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
}

struct Cookies {
    app: axum::Router,
    tl: String,
    manager: String,
    dev_a: String,
    dev_b: String,
}

async fn setup(pool: &PgPool) -> (Cookies, Seeded) {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    let cookies = Cookies {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        dev_b: login(app.clone(), "dev.b@test.local", PASSWORD).await,
        app,
    };
    (cookies, seeded)
}

async fn home(cookies: &Cookies, path: &str, cookie: &str) -> String {
    body_text(get_as(cookies.app.clone(), path, cookie).await).await
}

#[sqlx::test(migrations = "./migrations")]
async fn font_is_served_as_woff2_with_long_cache(pool: PgPool) {
    let app = common::test_app(pool).await;
    let response = get(app, "/static/albert-sans-latin-wght.woff2").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(CONTENT_TYPE).unwrap(), "font/woff2");
    assert_eq!(
        response.headers().get(CACHE_CONTROL).unwrap(),
        "public, max-age=31536000, immutable"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_marks_holidays_and_absences(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_holiday(&pool, "2027-01-06", "Dia de Reyes").await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-13", "").await;
    insert_pending(&pool, seeded.dev_b, "2027-01-20").await;

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains("<h1>Enero 2027</h1>"));
    assert!(page.contains("class=\"chip is-neutral\" title=\"Dia de Reyes\""));
    assert_eq!(
        page.matches("class=\"chip is-teal\" title=\"Ana Dev · Vacaciones\"")
            .count(),
        3
    );
    assert!(page.contains("class=\"chip is-amber\" title=\"Beto Dev · Permiso\""));
    assert_eq!(page.matches("day is-off").count(), 4);
    assert!(page.contains("href=\"/?month=2026-12\""));
    assert!(page.contains("href=\"/?month=2027-02\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_follows_profile_visibility(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-11", "").await;
    insert_pending(&pool, seeded.dev_a, "2027-01-20").await;

    let pending = "title=\"Ana Dev · Permiso\"";
    let approved = "title=\"Ana Dev · Vacaciones\"";
    for cookie in [&cookies.tl, &cookies.manager, &cookies.dev_a] {
        let page = home(&cookies, "/?month=2027-01", cookie).await;
        assert!(page.contains(pending));
        assert!(page.contains(approved));
    }
    let other = home(&cookies, "/?month=2027-01", &cookies.dev_b).await;
    assert!(!other.contains(pending));
    assert!(other.contains(approved));
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_limits_marks_per_day(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_holiday(&pool, "2027-01-12", "Dia de prueba").await;
    for user in [seeded.tl, seeded.dev_a, seeded.dev_b] {
        insert_approved(&pool, user, "2027-01-12", "2027-01-12", "").await;
    }

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains("+1 más"));
    assert!(!page.contains("+2 más"));
}

#[sqlx::test(migrations = "./migrations")]
async fn month_query_defaults_to_current_and_rejects_garbage(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let current: String = sqlx::query_scalar("select to_char(current_date, 'YYYY-MM')")
        .fetch_one(&pool)
        .await
        .unwrap();
    let default = home(&cookies, "/", &cookies.dev_a).await;
    assert!(default.contains("is-today"));
    let explicit = home(&cookies, &format!("/?month={current}"), &cookies.dev_a).await;
    assert!(explicit.contains("is-today"));
    let other = home(&cookies, "/?month=2001-02", &cookies.dev_a).await;
    assert!(!other.contains("is-today"));
    assert!(other.contains("<h1>Febrero 2001</h1>"));
    let invalid = get_as(cookies.app.clone(), "/?month=nope", &cookies.dev_a).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn week_agenda_never_leaks_other_peoples_notes(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    let today: String = sqlx::query_scalar("select current_date::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    insert_approved(&pool, seeded.dev_a, &today, &today, "Nota privada de Ana").await;

    let manager = home(&cookies, "/", &cookies.manager).await;
    assert!(manager.contains("Ana Dev"));
    assert!(!manager.contains("Nota privada"));
    let owner = home(&cookies, "/", &cookies.dev_a).await;
    assert!(owner.contains("Nota privada de Ana"));
    let other = home(&cookies, "/", &cookies.dev_b).await;
    assert!(other.contains("Ana Dev"));
    assert!(!other.contains("Nota privada"));
    let tl = home(&cookies, "/", &cookies.tl).await;
    assert!(tl.contains("Nota privada de Ana"));

    let month = home(&cookies, "/", &cookies.manager).await;
    assert!(!month.contains("title=\"Nota"));
}

#[sqlx::test(migrations = "./migrations")]
async fn current_section_is_marked_in_the_rail(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let users = home(&cookies, "/admin/users", &cookies.tl).await;
    assert!(users.contains("<a href=\"/admin/users\" aria-current=\"page\">Usuarios</a>"));
    assert_eq!(users.matches("aria-current=\"page\"").count(), 1);
    let mine = home(&cookies, "/absences", &cookies.dev_a).await;
    assert!(mine.contains("<a href=\"/absences\" aria-current=\"page\">Mis ausencias</a>"));
    assert_eq!(mine.matches("aria-current=\"page\"").count(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_marks_show_short_names_and_early_hours(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-11", "").await;
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours, status,
            decided_by, decided_at)
         select $1, t.id, t.unit, '2027-01-12', '2027-01-12', 2, 'approved', $2, now()
         from absence_types t where t.code = 'early'",
    )
    .bind(seeded.dev_b)
    .bind(seeded.tl)
    .execute(&pool)
    .await
    .unwrap();

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains(">Ana D.</span>"));
    assert!(page.contains("title=\"Ana Dev · Vacaciones\""));
    assert!(page.contains(">Beto D. · 2 h</span>"));
    assert!(page.contains("title=\"Beto Dev · Early · 2 h\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn absence_dates_read_in_short_spanish(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-13", "").await;
    insert_approved(&pool, seeded.dev_a, "2025-12-28", "2026-01-02", "").await;

    let calendar = home(&cookies, "/absences/calendar?month=2027-01", &cookies.tl).await;
    assert!(calendar.contains("<td>11 al 13 ene 2027</td>"));
    assert!(!calendar.contains("2027-01-11"));
    let mine = home(&cookies, "/absences", &cookies.dev_a).await;
    assert!(mine.contains("<td>28 dic 2025 al 2 ene 2026</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn month_pages_share_the_month_head(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    for path in ["/absences/calendar", "/holidays"] {
        let page = home(&cookies, &format!("{path}?month=2027-01"), &cookies.tl).await;
        assert!(page.contains("<h2>Enero 2027</h2>"), "{path}");
        assert!(page.contains(&format!("href=\"{path}?month=2026-12\">Anterior</a>")));
        assert!(page.contains(&format!("href=\"{path}\">Hoy</a>")));
        assert!(page.contains(&format!("href=\"{path}?month=2027-02\">Siguiente</a>")));
    }
}

async fn insert_deliverable(
    pool: &PgPool,
    title: &str,
    key: Option<&str>,
    owner: Option<i64>,
    status: &str,
    dates: (Option<&str>, Option<&str>, Option<&str>),
) -> i64 {
    sqlx::query_scalar(
        "insert into deliverables (title, jira_key, owner_id, status, committed_date, internal_date, delivered_on)
         values ($1, $2, $3, $4, $5::text::date, $6::text::date, $7::text::date) returning id",
    )
    .bind(title)
    .bind(key)
    .bind(owner)
    .bind(status)
    .bind(dates.0)
    .bind(dates.1)
    .bind(dates.2)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn reschedule(pool: &PgPool, id: i64, from: &str, to: &str) {
    let mut tx = pool.begin().await.unwrap();
    for (old, new, category, note) in [
        (None, from, "initial", None),
        (Some(from), to, "scope", Some("Cambio de alcance")),
    ] {
        sqlx::query(
            "insert into date_changes (deliverable_id, field, old_date, new_date, reason_category, reason_note, source, changed_by)
             values ($1, 'committed', $2::text::date, $3::text::date, $4, $5, 'portal', (select id from users where role = 'tl'))",
        )
        .bind(id)
        .bind(old)
        .bind(new)
        .bind(category)
        .bind(note)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("update deliverables set committed_date = $2::text::date where id = $1")
        .bind(id)
        .bind(to)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_marks_deliverable_dates(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_deliverable(
        &pool,
        "Modulo de reportes",
        Some("DEV-12"),
        Some(seeded.dev_a),
        "in_progress",
        (Some("2027-01-15"), Some("2027-01-12"), None),
    )
    .await;
    insert_deliverable(
        &pool,
        "Carga masiva de clientes historicos",
        None,
        Some(seeded.dev_a),
        "todo",
        (Some("2027-01-20"), None, None),
    )
    .await;
    insert_deliverable(
        &pool,
        "Listo",
        Some("DEV-13"),
        Some(seeded.dev_a),
        "delivered",
        (Some("2027-01-18"), Some("2027-01-14"), Some("2027-01-13")),
    )
    .await;
    insert_deliverable(
        &pool,
        "Cancelado",
        Some("DEV-14"),
        Some(seeded.dev_a),
        "cancelled",
        (Some("2027-01-21"), Some("2027-01-19"), None),
    )
    .await;

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains(
        "<span class=\"chip is-red\" title=\"Vence · DEV-12 · Modulo de reportes\">Vence · DEV-12</span>"
    ));
    assert!(page.contains(
        "<span class=\"chip is-amber\" title=\"Interna · DEV-12 · Modulo de reportes\">Interna · DEV-12</span>"
    ));
    assert!(page.contains(">Vence · Carga masiva de cl…</span>"));
    assert!(page.contains(
        "<span class=\"chip is-green\" title=\"Entregado · DEV-13 · Listo\">Entregado · DEV-13</span>"
    ));
    assert!(!page.contains("Vence · DEV-13"));
    assert!(!page.contains("Interna · DEV-13"));
    assert!(!page.contains("DEV-14"));
}

#[sqlx::test(migrations = "./migrations")]
async fn deliverable_marks_follow_profile_visibility(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_deliverable(
        &pool,
        "De Ana",
        Some("DEV-21"),
        Some(seeded.dev_a),
        "todo",
        (Some("2027-01-15"), None, None),
    )
    .await;
    insert_deliverable(
        &pool,
        "De Beto",
        Some("DEV-22"),
        Some(seeded.dev_b),
        "todo",
        (Some("2027-01-16"), None, None),
    )
    .await;
    insert_deliverable(
        &pool,
        "Sin dueño",
        Some("DEV-23"),
        None,
        "todo",
        (Some("2027-01-17"), None, None),
    )
    .await;

    for cookie in [&cookies.tl, &cookies.manager] {
        let page = home(&cookies, "/?month=2027-01", cookie).await;
        assert!(page.contains("Vence · DEV-21") && page.contains("Vence · DEV-22"));
        assert!(page.contains("Vence · DEV-23"));
    }
    let ana = home(&cookies, "/?month=2027-01", &cookies.dev_a).await;
    assert!(ana.contains("Vence · DEV-21"));
    assert!(!ana.contains("DEV-22") && !ana.contains("DEV-23"));
    let beto = home(&cookies, "/?month=2027-01", &cookies.dev_b).await;
    assert!(beto.contains("Vence · DEV-22"));
    assert!(!beto.contains("DEV-21"));
}

#[sqlx::test(migrations = "./migrations")]
async fn upcoming_deadlines_list_open_deliverables_with_the_original_date_struck(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    let moved = insert_deliverable(
        &pool,
        "Reprogramado",
        Some("DEV-31"),
        Some(seeded.dev_a),
        "in_progress",
        (Some("2027-01-14"), Some("2027-01-13"), None),
    )
    .await;
    reschedule(&pool, moved, "2027-01-14", "2027-01-16").await;
    insert_deliverable(
        &pool,
        "Sin cambios",
        Some("DEV-32"),
        Some(seeded.dev_b),
        "todo",
        (Some("2027-01-20"), None, None),
    )
    .await;
    insert_deliverable(
        &pool,
        "Ya entregado",
        Some("DEV-33"),
        Some(seeded.dev_a),
        "delivered",
        (Some("2027-01-10"), None, Some("2027-01-09")),
    )
    .await;
    for index in 0..5 {
        insert_deliverable(
            &pool,
            &format!("Extra {index}"),
            None,
            None,
            "todo",
            (Some("2027-03-01"), None, None),
        )
        .await;
    }

    let page = home(&cookies, "/", &cookies.tl).await;
    assert!(page.contains("<h3>Próximos vencimientos</h3>"));
    let section =
        &page[page.find("Próximos vencimientos").unwrap()..page.find("Esta semana").unwrap()];
    assert!(
        section.contains("<span class=\"when\">16 ene 2027</span><strong>Reprogramado</strong>")
    );
    assert!(section.contains("DEV-31 · Ana Dev · interna 13 ene 2027 <s>14 ene 2027</s>"));
    assert!(section.contains("DEV-32 · Beto Dev</small>"));
    assert!(!section.contains("Ya entregado"));
    assert_eq!(section.matches("<li>").count(), 5);
    assert_eq!(section.matches("<s>").count(), 1);
    let first = section.find("Reprogramado").unwrap();
    let second = section.find("Sin cambios").unwrap();
    assert!(first < second);

    let own = home(&cookies, "/", &cookies.dev_b).await;
    let own = &own[own.find("Próximos vencimientos").unwrap()..own.find("Esta semana").unwrap()];
    assert!(own.contains("DEV-32") && !own.contains("DEV-31"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_stats_count_pending_date_changes_and_deadlines_within_fourteen_days(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    let mut ids = Vec::new();
    for offset in [3, 40] {
        let id: i64 = sqlx::query_scalar(
            "insert into deliverables (title, owner_id, committed_date)
             values ('Con fecha', $1, current_date + $2::int) returning id",
        )
        .bind(seeded.dev_a)
        .bind(offset)
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    let far = ids[1];
    sqlx::query(
        "insert into date_change_requests (deliverable_id, field, old_date, new_date, source)
         values ($1, 'committed', current_date + 40, current_date + 50, 'jira')",
    )
    .bind(far)
    .execute(&pool)
    .await
    .unwrap();

    let tl = home(&cookies, "/", &cookies.tl).await;
    assert!(tl.contains(
        "<a class=\"stat\" href=\"/date-requests\"><b>1</b>cambios de fecha por aprobar</a>"
    ));
    assert!(tl.contains("<b>1</b>vencen en 14 días"));
    let dev = home(&cookies, "/", &cookies.dev_a).await;
    assert!(!dev.contains("cambios de fecha por aprobar"));
}

#[sqlx::test(migrations = "./migrations")]
async fn rail_links_follow_the_profile(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    for cookie in [&cookies.tl, &cookies.manager, &cookies.dev_a] {
        let page = home(&cookies, "/", cookie).await;
        assert!(page.contains(">Entregables</a>") && page.contains(">Releases</a>"));
    }
    let tl = home(&cookies, "/", &cookies.tl).await;
    assert!(tl.contains("<h3>Aprobaciones</h3>"));
    assert!(tl.contains(">Cambios de fecha</a>") && tl.contains(">Jira</a>"));
    for cookie in [&cookies.manager, &cookies.dev_a] {
        let page = home(&cookies, "/", cookie).await;
        assert!(!page.contains("Cambios de fecha</a>"));
        assert!(!page.contains(">Jira</a>"));
        assert!(!page.contains("Aprobaciones"));
    }
}
