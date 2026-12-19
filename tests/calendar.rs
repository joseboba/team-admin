mod common;

use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use common::{PASSWORD, Seeded, body_text, get, get_as, htmx_get, login};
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
async fn app_script_is_served_with_the_script_type(pool: PgPool) {
    let app = common::test_app(pool).await;
    let response = get(app, "/static/app.js").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(CONTENT_TYPE).unwrap(),
        "text/javascript; charset=utf-8"
    );
    let script = body_text(response).await;
    assert!(script.contains("portal:saved"));
}

#[sqlx::test(migrations = "./migrations")]
async fn pages_carry_no_inline_scripts_or_styles(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-12", "Viaje").await;
    for path in [
        "/?month=2027-01",
        "/admin/users",
        "/admin/absence-types",
        "/absences",
    ] {
        let page = home(&cookies, path, &cookies.tl).await;
        assert!(!page.contains(" style=\""), "{path}");
        assert!(!page.contains("<script>"), "{path}");
        assert!(!page.contains(" onclick="), "{path}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_marks_holidays_and_absences(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_holiday(&pool, "2027-01-06", "Dia de Reyes").await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-13", "").await;
    insert_pending(&pool, seeded.dev_b, "2027-01-20").await;

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains("<h1>Enero 2027</h1>"));
    assert!(page.contains("class=\"ev c-violet\" title=\"Dia de Reyes\""));
    assert_eq!(
        page.matches("class=\"ev c-teal\" title=\"Ana Dev · Vacaciones\"")
            .count(),
        3
    );
    assert!(page.contains("class=\"ev c-amber pend\" title=\"Beto Dev · Permiso\""));
    assert_eq!(page.matches("day off").count(), 4);
    assert!(page.contains("href=\"/?month=2026-12\""));
    assert!(page.contains("href=\"/?month=2027-02\""));
    assert!(!page.contains("is-today"));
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
    assert!(!other.contains(approved));
    assert!(!other.contains("Ana Dev"));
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
    let panel = home(&cookies, "/calendar/day?date=2027-01-12", &cookies.tl).await;
    assert!(panel.contains("4 actividades"));
}

#[sqlx::test(migrations = "./migrations")]
async fn month_query_defaults_to_current_and_rejects_garbage(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let current: String = sqlx::query_scalar("select to_char(current_date, 'YYYY-MM')")
        .fetch_one(&pool)
        .await
        .unwrap();
    let default = home(&cookies, "/", &cookies.dev_a).await;
    assert_eq!(default.matches(" today\" aria-pressed").count(), 1);
    let explicit = home(&cookies, &format!("/?month={current}"), &cookies.dev_a).await;
    assert_eq!(explicit.matches(" today\" aria-pressed").count(), 1);
    let other = home(&cookies, "/?month=2001-02", &cookies.dev_a).await;
    assert_eq!(other.matches(" today\" aria-pressed").count(), 0);
    assert!(other.contains("<h1>Febrero 2001</h1>"));
    let invalid = get_as(cookies.app.clone(), "/?month=nope", &cookies.dev_a).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn filters_live_in_the_url_and_hide_their_marks(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_holiday(&pool, "2027-01-06", "Dia de Reyes").await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-11", "").await;

    let page = home(&cookies, "/?month=2027-01&hide=holidays", &cookies.tl).await;
    assert!(!page.contains("Dia de Reyes"));
    assert!(page.contains("Ana Dev · Vacaciones"));
    assert!(page.contains("aria-pressed=\"false\" href=\"/?month=2027-01\""));
    assert!(page.contains("href=\"/?month=2027-01&#38;hide=absences,holidays\""));
    assert!(page.contains("href=\"/?month=2026-12&#38;hide=holidays\""));

    let all_hidden = home(
        &cookies,
        "/?month=2027-01&hide=absences,holidays,internal,due",
        &cookies.tl,
    )
    .await;
    assert!(!all_hidden.contains("Ana Dev"));
    assert!(!all_hidden.contains("Dia de Reyes"));
}

#[sqlx::test(migrations = "./migrations")]
async fn day_panel_never_leaks_other_peoples_notes(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(
        &pool,
        seeded.dev_a,
        "2027-01-11",
        "2027-01-11",
        "Nota privada de Ana",
    )
    .await;
    let path = "/?month=2027-01&day=2027-01-11";

    let manager = home(&cookies, path, &cookies.manager).await;
    assert!(manager.contains("Ana Dev"));
    assert!(!manager.contains("Nota privada"));
    let owner = home(&cookies, path, &cookies.dev_a).await;
    assert!(owner.contains("Nota privada de Ana"));
    let other = home(&cookies, path, &cookies.dev_b).await;
    assert!(!other.contains("Ana Dev"));
    assert!(!other.contains("Nota privada"));
    let tl = home(&cookies, path, &cookies.tl).await;
    assert!(tl.contains("Nota privada de Ana"));

    let grid_only = home(&cookies, "/?month=2027-01&day=2027-01-20", &cookies.manager).await;
    assert!(!grid_only.contains("Nota"));
}

#[sqlx::test(migrations = "./migrations")]
async fn current_section_is_marked_in_the_rail(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let users = home(&cookies, "/admin/users", &cookies.tl).await;
    assert!(users.contains("<a href=\"/admin/users\" aria-current=\"page\">"));
    assert_eq!(users.matches("aria-current=\"page\"").count(), 1);
    let mine = home(&cookies, "/absences", &cookies.dev_a).await;
    assert!(mine.contains("<a href=\"/absences\" aria-current=\"page\">"));
    assert_eq!(mine.matches("aria-current=\"page\"").count(), 1);
    let calendar = home(&cookies, "/", &cookies.dev_a).await;
    assert!(calendar.contains("<a href=\"/\" aria-current=\"page\">"));
    assert_eq!(calendar.matches("aria-current=\"page\"").count(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn month_calendar_marks_show_short_names_and_half_days(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-11", "").await;
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, half_day,
            status, decided_by, decided_at)
         select $1, t.id, t.unit, '2027-01-12', '2027-01-12', true, 'approved', $2, now()
         from absence_types t where t.code = 'early'",
    )
    .bind(seeded.dev_b)
    .bind(seeded.tl)
    .execute(&pool)
    .await
    .unwrap();

    let page = home(&cookies, "/?month=2027-01", &cookies.tl).await;
    assert!(page.contains("<span>Ana D.</span>"));
    assert!(page.contains("title=\"Ana Dev · Vacaciones\""));
    assert!(page.contains("<span>Beto D. · medio día</span>"));
    assert!(page.contains("title=\"Beto Dev · Early\""));
    let panel = home(&cookies, "/calendar/day?date=2027-01-12", &cookies.tl).await;
    assert!(panel.contains("12 ene 2027 · medio día"));
}

#[sqlx::test(migrations = "./migrations")]
async fn absence_dates_read_in_short_spanish(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_approved(&pool, seeded.dev_a, "2027-01-11", "2027-01-13", "").await;
    insert_approved(&pool, seeded.dev_a, "2025-12-28", "2026-01-02", "").await;

    let panel = home(&cookies, "/calendar/day?date=2027-01-12", &cookies.tl).await;
    assert!(panel.contains("11 al 13 ene 2027"));
    assert!(!panel.contains("2027-01-11"));
    let mine = home(&cookies, "/absences", &cookies.dev_a).await;
    assert!(mine.contains(">28 dic 2025 al 2 ene 2026</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn removed_month_pages_redirect_to_the_calendar(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let current: String = sqlx::query_scalar("select to_char(current_date, 'YYYY-MM')")
        .fetch_one(&pool)
        .await
        .unwrap();
    for path in ["/absences/calendar", "/holidays"] {
        for cookie in [&cookies.tl, &cookies.manager, &cookies.dev_a] {
            let moved = get_as(
                cookies.app.clone(),
                &format!("{path}?month=2027-01"),
                cookie,
            )
            .await;
            assert_eq!(moved.status(), StatusCode::SEE_OTHER, "{path}");
            assert_eq!(common::location(&moved).as_deref(), Some("/?month=2027-01"));
        }
        let plain = get_as(cookies.app.clone(), path, &cookies.tl).await;
        assert_eq!(
            common::location(&plain),
            Some(format!("/?month={current}")),
            "{path}"
        );
    }
    let page = home(&cookies, "/", &cookies.tl).await;
    assert!(!page.contains("href=\"/holidays\""));
    assert!(!page.contains("href=\"/absences/calendar\""));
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
        "<span class=\"ev c-coral\" title=\"Modulo de reportes\"><span>Vence · DEV-12</span></span>"
    ));
    assert!(page.contains(
        "<span class=\"ev c-amber\" title=\"Modulo de reportes\"><span>Interna · DEV-12</span></span>"
    ));
    assert!(page.contains("<span>Vence · Carga masiva de cl…</span>"));
    assert!(page.contains(
        "<span class=\"ev c-green\" title=\"Listo\"><span>Entregado · DEV-13</span></span>"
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
        (Some("2027-01-15"), Some("2027-01-14"), None),
    )
    .await;
    insert_deliverable(
        &pool,
        "De Beto",
        Some("DEV-22"),
        Some(seeded.dev_b),
        "todo",
        (Some("2027-01-16"), Some("2027-01-15"), None),
    )
    .await;
    insert_deliverable(
        &pool,
        "Sin dueño",
        Some("DEV-23"),
        None,
        "todo",
        (Some("2027-01-17"), Some("2027-01-16"), None),
    )
    .await;

    for cookie in [&cookies.tl, &cookies.manager] {
        let page = home(&cookies, "/?month=2027-01", cookie).await;
        assert!(page.contains("Vence · DEV-21") && page.contains("Vence · DEV-22"));
        assert!(page.contains("Vence · DEV-23"));
    }
    let ana = home(&cookies, "/?month=2027-01", &cookies.dev_a).await;
    assert!(ana.contains("Interna · DEV-21"));
    assert!(!ana.contains("Vence"));
    assert!(!ana.contains("Vencimientos"));
    assert!(!ana.contains("DEV-22") && !ana.contains("DEV-23"));
    let beto = home(&cookies, "/?month=2027-01", &cookies.dev_b).await;
    assert!(beto.contains("Interna · DEV-22"));
    assert!(!beto.contains("DEV-21"));
    let hidden_due = home(&cookies, "/?month=2027-01&hide=due", &cookies.tl).await;
    assert!(hidden_due.contains("Interna · DEV-21") && !hidden_due.contains("Vence · DEV-21"));
}

#[sqlx::test(migrations = "./migrations")]
async fn rescheduled_deliverables_show_their_current_date_in_the_panel(pool: PgPool) {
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

    let old = home(&cookies, "/calendar/day?date=2027-01-14", &cookies.tl).await;
    assert!(!old.contains("Reprogramado"));
    let new = home(&cookies, "/calendar/day?date=2027-01-16", &cookies.tl).await;
    assert!(new.contains("Reprogramado"));
    assert!(new.contains("En curso"));
    assert!(new.contains(&format!("href=\"/deliverables/{moved}\"")));
}

#[sqlx::test(migrations = "./migrations")]
async fn rail_counts_pending_requests_and_date_changes(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    let far: i64 = sqlx::query_scalar(
        "insert into deliverables (title, owner_id, committed_date)
         values ('Con fecha', $1, current_date + 40) returning id",
    )
    .bind(seeded.dev_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into date_change_requests
            (deliverable_id, field, old_date, new_date, source, reason_category, reason_note, requested_by)
         values ($1, 'committed', current_date + 40, current_date + 50, 'dev', 'scope', 'Más alcance', $2)",
    )
    .bind(far)
    .bind(seeded.dev_a)
    .execute(&pool)
    .await
    .unwrap();
    insert_pending(&pool, seeded.dev_b, "2030-03-04").await;

    let tl = home(&cookies, "/", &cookies.tl).await;
    assert!(tl.contains(
        "Cambios de fecha</span><span class=\"badge\" aria-label=\"1 pendientes\">1</span>"
    ));
    assert!(tl.contains(
        "Ausencias por aprobar</span><span class=\"badge\" aria-label=\"1 pendientes\">1</span>"
    ));
    let dev = home(&cookies, "/", &cookies.dev_a).await;
    assert!(!dev.contains("badge"));
}

#[sqlx::test(migrations = "./migrations")]
async fn rail_links_follow_the_profile(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    for cookie in [&cookies.tl, &cookies.manager, &cookies.dev_a] {
        let page = home(&cookies, "/", cookie).await;
        assert!(page.contains(">Calendario</span>"));
        assert!(page.contains(">Entregables</span>") && page.contains(">Releases</span>"));
    }
    let tl = home(&cookies, "/", &cookies.tl).await;
    assert!(tl.contains("<h3><span class=\"label\">Aprobaciones</span></h3>"));
    assert!(tl.contains(">Cambios de fecha</span>"));
    assert!(tl.contains(">Mis ausencias</span>") && tl.contains(">Saldos</span>"));
    for name in ["Usuarios", "Tipos de ausencia", "Cupos", "Países"] {
        assert!(tl.contains(&format!(">{name}</span>")), "{name}");
    }
    let manager = home(&cookies, "/", &cookies.manager).await;
    assert!(manager.contains(">Saldos</span>"));
    assert!(!manager.contains(">Mis ausencias</span>"));
    for cookie in [&cookies.manager, &cookies.dev_a] {
        let page = home(&cookies, "/", cookie).await;
        assert!(!page.contains(">Cambios de fecha</span>"));
        assert!(!page.contains("Aprobaciones"));
    }
    let dev = home(&cookies, "/", &cookies.dev_a).await;
    assert!(dev.contains(">Mis ausencias</span>") && !dev.contains(">Saldos</span>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn day_panel_actions_follow_the_profile(pool: PgPool) {
    let (cookies, seeded) = setup(&pool).await;
    insert_pending(&pool, seeded.dev_a, "2027-01-20").await;
    let id: i64 = sqlx::query_scalar("select max(id) from absences")
        .fetch_one(&pool)
        .await
        .unwrap();
    insert_holiday(&pool, "2027-01-20", "Dia de prueba").await;
    let path = "/calendar/day?date=2027-01-20";
    let edit = format!("href=\"/absences/{id}/edit\"");
    let delete = format!("href=\"/absences/{id}/delete\"");
    let holiday = "href=\"/holidays/GT/2027-01-20/edit\"";

    let tl = home(&cookies, path, &cookies.tl).await;
    assert!(tl.contains(&edit) && tl.contains(&delete) && tl.contains(holiday));
    assert!(tl.contains("aria-label=\"Agregar actividad en este día\""));

    let owner = home(&cookies, path, &cookies.dev_a).await;
    assert!(owner.contains(&edit) && owner.contains(&delete));
    assert!(!owner.contains(holiday));

    let other = home(&cookies, path, &cookies.dev_b).await;
    assert!(!other.contains("Ana Dev"));
    assert!(!other.contains(&edit));

    let manager = home(&cookies, path, &cookies.manager).await;
    assert!(manager.contains("Ana Dev") && manager.contains("Dia de prueba"));
    assert!(!manager.contains("data-dialog"));
    assert!(!manager.contains("Agregar actividad"));

    for (cookie, has_fab) in [
        (&cookies.tl, true),
        (&cookies.dev_a, true),
        (&cookies.manager, false),
    ] {
        let page = home(&cookies, "/?month=2027-01", cookie).await;
        assert_eq!(page.contains("class=\"fab\""), has_fab);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn an_empty_day_teaches_the_plus_button(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let tl = home(&cookies, "/calendar/day?date=2027-01-21", &cookies.tl).await;
    assert!(tl.contains("Día libre"));
    assert!(tl.contains("Usa el botón +"));
    assert!(tl.contains("Jueves 21"));
    let manager = home(&cookies, "/calendar/day?date=2027-01-21", &cookies.manager).await;
    assert!(!manager.contains("Usa el botón +"));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_new_activity_dialog_follows_the_profile(pool: PgPool) {
    let (cookies, _) = setup(&pool).await;
    let holiday = htmx_get(
        cookies.app.clone(),
        "/calendar/new?kind=holiday&date=2027-01-10",
        &cookies.tl,
    )
    .await;
    assert_eq!(holiday.status(), StatusCode::OK);
    let holiday = body_text(holiday).await;
    assert!(!holiday.contains("<html"));
    assert!(holiday.contains("name=\"day\" type=\"date\" value=\"2027-01-10\""));
    assert!(holiday.contains("name=\"kind\" value=\"holiday\" checked"));
    assert!(holiday.contains("value=\"deliverable\""));

    let deliverable = body_text(
        htmx_get(
            cookies.app.clone(),
            "/calendar/new?kind=deliverable&date=2027-01-10",
            &cookies.tl,
        )
        .await,
    )
    .await;
    assert!(deliverable.contains("name=\"committed_date\" type=\"date\" value=\"2027-01-10\""));

    let absence = body_text(
        htmx_get(
            cookies.app.clone(),
            "/calendar/new?date=2027-01-10",
            &cookies.tl,
        )
        .await,
    )
    .await;
    assert!(absence.contains("name=\"user_id\""));
    assert!(absence.contains("name=\"start_date\" type=\"date\" value=\"2027-01-10\""));
    assert!(absence.contains("Por horas"));

    let dev = body_text(
        htmx_get(
            cookies.app.clone(),
            "/calendar/new?kind=holiday&date=2027-01-10",
            &cookies.dev_a,
        )
        .await,
    )
    .await;
    assert!(!dev.contains("name=\"user_id\""));
    assert!(!dev.contains("name=\"kind\""));
    assert!(dev.contains("name=\"start_date\""));

    let manager = htmx_get(cookies.app.clone(), "/calendar/new", &cookies.manager).await;
    assert_eq!(manager.status(), StatusCode::FORBIDDEN);
}
