mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, login, post_form};
use sqlx::PgPool;

struct Session {
    app: Router,
    tl: String,
    manager: String,
    dev_a: String,
    dev_b: String,
}

async fn setup(pool: &PgPool) -> (Session, Seeded) {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    let session = Session {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        manager: login(app.clone(), "manager@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
        dev_b: login(app.clone(), "dev.b@test.local", PASSWORD).await,
        app,
    };
    (session, seeded)
}

async fn type_id(pool: &PgPool, code: &str) -> i64 {
    sqlx::query_scalar("select id from absence_types where code = $1")
        .bind(code)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn set_quota(pool: &PgPool, user: i64, code: &str, period_start: &str, amount: &str) {
    sqlx::query(
        "insert into absence_quotas (user_id, absence_type_id, period_start, amount)
         values ($1, $2, $3::date, $4::text::numeric)",
    )
    .bind(user)
    .bind(type_id(pool, code).await)
    .bind(period_start)
    .bind(amount)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_absence(
    pool: &PgPool,
    user: i64,
    code: &str,
    start: &str,
    end: &str,
    status: &str,
    note: &str,
) -> i64 {
    let decided = status == "approved";
    sqlx::query_scalar(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, note,
            decided_by, decided_at)
         select $1, t.id, t.unit, $3::date, $4::date, $5, $6,
            case when $7 then (select id from users where role = 'tl') end,
            case when $7 then now() end
         from absence_types t where t.code = $2
         returning id",
    )
    .bind(user)
    .bind(code)
    .bind(start)
    .bind(end)
    .bind(status)
    .bind(note)
    .bind(decided)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn request_vacation(
    session: &Session,
    pool: &PgPool,
    cookie: &str,
    start: &str,
    end: &str,
    note: &str,
) -> axum::http::Response<axum::body::Body> {
    let vacation = type_id(pool, "vacation").await.to_string();
    post_form(
        session.app.clone(),
        "/absences",
        &[
            ("absence_type_id", &vacation),
            ("start_date", start),
            ("end_date", end),
            ("hours", ""),
            ("note", note),
        ],
        Some(cookie),
    )
    .await
}

async fn latest_absence(pool: &PgPool) -> i64 {
    sqlx::query_scalar("select max(id) from absences")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn request_approval_lowers_the_vacation_balance(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    set_quota(&pool, seeded.dev_a, "vacation", "2027-01-01", "20").await;

    let response = request_vacation(
        &session,
        &pool,
        &session.dev_a,
        "2027-01-04",
        "2027-01-08",
        "Viaje familiar",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

    let balances = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(balances.contains("<td class=\"num\">20 d</td>"));
    assert!(balances.contains("<td class=\"num\">5 d</td>"));

    let id = latest_absence(&pool).await;
    let inbox = body_text(get_as(session.app.clone(), "/absences/inbox", &session.tl).await).await;
    assert!(inbox.contains("Viaje familiar"));
    assert!(inbox.contains(
        "<td class=\"num\">20 d</td>\n    <td class=\"num\">0 d</td>\n    <td class=\"num\">15 d</td>"
    ));

    let approved = post_form(
        session.app.clone(),
        &format!("/absences/{id}/approve"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(approved.status(), StatusCode::OK);
    assert!(body_text(approved).await.contains("Aprobada"));

    let balances = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(balances.contains("<td class=\"num\">15 d</td>"));
    assert!(balances.contains("<td class=\"num\">0 d</td>"));

    let again = post_form(
        session.app.clone(),
        &format!("/absences/{id}/reject"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn rejecting_keeps_the_balance(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    set_quota(&pool, seeded.dev_a, "vacation", "2027-01-01", "20").await;
    request_vacation(
        &session,
        &pool,
        &session.dev_a,
        "2027-01-04",
        "2027-01-08",
        "",
    )
    .await;
    let id = latest_absence(&pool).await;

    let rejected = post_form(
        session.app.clone(),
        &format!("/absences/{id}/reject"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert!(body_text(rejected).await.contains("Rechazada"));

    let balances = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027",
            &session.manager,
        )
        .await,
    )
    .await;
    assert!(balances.contains("<td class=\"num\">20 d</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn notes_follow_the_visibility_rule(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    insert_absence(
        &pool,
        seeded.dev_a,
        "vacation",
        "2027-01-11",
        "2027-01-12",
        "approved",
        "Nota privada de Ana",
    )
    .await;
    insert_absence(
        &pool,
        seeded.dev_b,
        "permission",
        "2027-01-20",
        "2027-01-20",
        "approved",
        "Nota privada de Beto",
    )
    .await;
    let path = "/absences/calendar?month=2027-01";

    let manager = body_text(get_as(session.app.clone(), path, &session.manager).await).await;
    assert!(manager.contains("Ana Dev"));
    assert!(manager.contains("Beto Dev"));
    assert!(!manager.contains("Nota privada"));

    let dev = body_text(get_as(session.app.clone(), path, &session.dev_a).await).await;
    assert!(dev.contains("Nota privada de Ana"));
    assert!(!dev.contains("Nota privada de Beto"));

    let tl = body_text(get_as(session.app.clone(), path, &session.tl).await).await;
    assert!(tl.contains("Nota privada de Ana"));
    assert!(tl.contains("Nota privada de Beto"));
}

#[sqlx::test(migrations = "./migrations")]
async fn overlap_and_cancellation_rules(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let first = request_vacation(
        &session,
        &pool,
        &session.dev_a,
        "2027-02-01",
        "2027-02-05",
        "",
    )
    .await;
    assert_eq!(first.status(), StatusCode::SEE_OTHER);
    let pending = latest_absence(&pool).await;

    let overlap = request_vacation(
        &session,
        &pool,
        &session.dev_a,
        "2027-02-05",
        "2027-02-09",
        "",
    )
    .await;
    assert_eq!(overlap.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let foreign = post_form(
        session.app.clone(),
        &format!("/absences/{pending}/cancel"),
        &[],
        Some(&session.dev_b),
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

    let cancelled = post_form(
        session.app.clone(),
        &format!("/absences/{pending}/cancel"),
        &[],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(cancelled.status(), StatusCode::SEE_OTHER);
    let status: String = sqlx::query_scalar("select status from absences where id = $1")
        .bind(pending)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");

    request_vacation(
        &session,
        &pool,
        &session.dev_a,
        "2027-02-01",
        "2027-02-05",
        "",
    )
    .await;
    let second = latest_absence(&pool).await;
    post_form(
        session.app.clone(),
        &format!("/absences/{second}/approve"),
        &[],
        Some(&session.tl),
    )
    .await;
    let denied = post_form(
        session.app.clone(),
        &format!("/absences/{second}/cancel"),
        &[],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn manager_cannot_request_absences(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let response = request_vacation(
        &session,
        &pool,
        &session.manager,
        "2027-02-01",
        "2027-02-05",
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn early_is_requested_in_hours(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let early = type_id(&pool, "early").await.to_string();
    let form = |hours: &'static str| {
        let early = early.clone();
        let app = session.app.clone();
        let cookie = session.dev_a.clone();
        async move {
            post_form(
                app,
                "/absences",
                &[
                    ("absence_type_id", &early),
                    ("start_date", "2027-01-12"),
                    ("end_date", ""),
                    ("hours", hours),
                    ("note", ""),
                ],
                Some(&cookie),
            )
            .await
        }
    };
    assert_eq!(form("9").await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(form("2").await.status(), StatusCode::SEE_OTHER);
    let hours: f64 = sqlx::query_scalar("select hours::float8 from absences where user_id = $1")
        .bind(seeded.dev_a)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(hours, 2.0);
}

#[sqlx::test(migrations = "./migrations")]
async fn business_days_discounts_weekends_and_country_holidays(pool: PgPool) {
    sqlx::query("insert into countries (code, name) values ('SV', 'El Salvador')")
        .execute(&pool)
        .await
        .unwrap();
    let days = |country: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>("select business_days('2027-01-01', '2027-01-31', $1)")
                .bind(country)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(days("GT").await, 21);

    sqlx::query("insert into holidays (country_code, day, name) values ('GT', '2027-01-06', 'Dia de prueba')")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(days("GT").await, 20);
    assert_eq!(days("SV").await, 21);

    sqlx::query(
        "insert into holidays (country_code, day, name) values ('GT', '2027-01-09', 'Sabado')",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(days("GT").await, 20);
}

#[sqlx::test(migrations = "./migrations")]
async fn vacation_balance_skips_holidays_inside_the_absence(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    set_quota(&pool, seeded.dev_a, "vacation", "2027-01-01", "20").await;
    let holiday = post_form(
        session.app.clone(),
        "/admin/holidays",
        &[
            ("country_code", "GT"),
            ("day", "2027-01-06"),
            ("name", "Dia de Reyes"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(holiday.status(), StatusCode::SEE_OTHER);

    insert_absence(
        &pool,
        seeded.dev_a,
        "vacation",
        "2027-01-04",
        "2027-01-08",
        "approved",
        "",
    )
    .await;
    let balances = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(balances.contains("<td class=\"num\">4 d</td>"));
    assert!(balances.contains("<td class=\"num\">16 d</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_marks_and_removes_holidays_and_everyone_sees_them(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let added = post_form(
        session.app.clone(),
        "/admin/holidays",
        &[
            ("country_code", "gt"),
            ("day", "2027-09-15"),
            ("name", "Independencia"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(
        common::location(&added).as_deref(),
        Some("/holidays?month=2027-09")
    );

    let duplicate = post_form(
        session.app.clone(),
        "/admin/holidays",
        &[
            ("country_code", "GT"),
            ("day", "2027-09-15"),
            ("name", "Otra vez"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);

    for cookie in [&session.tl, &session.manager, &session.dev_a] {
        let page = get_as(session.app.clone(), "/holidays?month=2027-09", cookie).await;
        assert_eq!(page.status(), StatusCode::OK);
        assert!(body_text(page).await.contains("Independencia"));
    }
    let calendar = body_text(
        get_as(
            session.app.clone(),
            "/absences/calendar?month=2027-09",
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(calendar.contains("class=\"is-neutral\""));

    let removed = post_form(
        session.app.clone(),
        "/admin/holidays/delete",
        &[("country_code", "GT"), ("day", "2027-09-15")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(removed.status(), StatusCode::SEE_OTHER);
    let page = body_text(
        get_as(
            session.app.clone(),
            "/holidays?month=2027-09",
            &session.manager,
        )
        .await,
    )
    .await;
    assert!(!page.contains("Independencia"));
}

#[sqlx::test(migrations = "./migrations")]
async fn holiday_admin_routes_reject_manager_and_dev(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let routes: [(&str, &[(&str, &str)]); 5] = [
        (
            "/admin/holidays",
            &[("country_code", "GT"), ("day", "2027-09-15"), ("name", "X")],
        ),
        (
            "/admin/holidays/delete",
            &[("country_code", "GT"), ("day", "2027-09-15")],
        ),
        (
            "/admin/holidays/review",
            &[("country_code", "GT"), ("month", "2027-09")],
        ),
        (
            "/admin/countries",
            &[("code", "SV"), ("name", "El Salvador")],
        ),
        ("/admin/quotas", &[]),
    ];
    for (path, form) in routes {
        for cookie in [&session.manager, &session.dev_a] {
            let response = post_form(session.app.clone(), path, form, Some(cookie)).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }
    let count: i64 = sqlx::query_scalar("select count(*) from holidays")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn home_reminder_disappears_after_the_month_is_reviewed(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let month: String = sqlx::query_scalar("select to_char(current_date, 'YYYY-MM')")
        .fetch_one(&pool)
        .await
        .unwrap();
    let reminder = "Marca los festivos de este mes";

    assert!(
        body_text(get_as(session.app.clone(), "/", &session.tl).await)
            .await
            .contains(reminder)
    );
    assert!(
        !body_text(get_as(session.app.clone(), "/", &session.manager).await)
            .await
            .contains(reminder)
    );

    let reviewed = post_form(
        session.app.clone(),
        "/admin/holidays/review",
        &[("country_code", "GT"), ("month", &month)],
        Some(&session.tl),
    )
    .await;
    assert_eq!(reviewed.status(), StatusCode::SEE_OTHER);
    assert!(
        !body_text(get_as(session.app.clone(), "/", &session.tl).await)
            .await
            .contains(reminder)
    );

    sqlx::query("insert into countries (code, name) values ('SV', 'El Salvador')")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !body_text(get_as(session.app.clone(), "/", &session.tl).await)
            .await
            .contains(reminder)
    );

    sqlx::query("update users set country_code = 'SV' where email = 'dev.a@test.local'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        body_text(get_as(session.app.clone(), "/", &session.tl).await)
            .await
            .contains(reminder)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn home_shows_the_week_and_the_pending_counter(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, note, decided_by, decided_at)
         select $1, t.id, t.unit, current_date, current_date, 'approved', 'Nota de la semana', $2, now()
         from absence_types t where t.code = 'permission'",
    )
    .bind(seeded.dev_a)
    .bind(seeded.tl)
    .execute(&pool)
    .await
    .unwrap();
    insert_absence(
        &pool,
        seeded.dev_b,
        "vacation",
        "2030-03-04",
        "2030-03-05",
        "pending",
        "",
    )
    .await;

    let tl = body_text(get_as(session.app.clone(), "/", &session.tl).await).await;
    assert!(tl.contains("<strong>Ana Dev</strong><small>Permiso"));
    assert!(tl.contains("Nota de la semana"));
    assert!(tl.contains("<b>1</b>por aprobar"));

    let manager = body_text(get_as(session.app.clone(), "/", &session.manager).await).await;
    assert!(manager.contains("<strong>Ana Dev</strong><small>Permiso"));
    assert!(!manager.contains("Nota de la semana"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_manages_types_quotas_and_countries(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let created = post_form(
        session.app.clone(),
        "/admin/absence-types",
        &[
            ("code", "medical"),
            ("name", "Cita medica"),
            ("unit", "hour"),
            ("quota_period", "month"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let bad = post_form(
        session.app.clone(),
        "/admin/absence-types",
        &[
            ("code", "Bad Code"),
            ("name", "X"),
            ("unit", "day"),
            ("quota_period", "year"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let vacation = type_id(&pool, "vacation").await.to_string();
    let user = seeded.dev_a.to_string();
    let saved = post_form(
        session.app.clone(),
        "/admin/quotas",
        &[
            ("user_id", &user),
            ("absence_type_id", &vacation),
            ("period_start", "2027-01-01"),
            ("amount", "15"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let misaligned = post_form(
        session.app.clone(),
        "/admin/quotas",
        &[
            ("user_id", &user),
            ("absence_type_id", &vacation),
            ("period_start", "2027-03-01"),
            ("amount", "15"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(misaligned.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_text(
        get_as(
            session.app.clone(),
            "/admin/quotas?period=2027-06-10",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(page.contains("value=\"15\""));

    let country = post_form(
        session.app.clone(),
        "/admin/countries",
        &[("code", "sv"), ("name", "El Salvador")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(country.status(), StatusCode::SEE_OTHER);
    let list = body_text(get_as(session.app.clone(), "/admin/countries", &session.tl).await).await;
    assert!(list.contains("El Salvador"));
    let types =
        body_text(get_as(session.app.clone(), "/admin/absence-types", &session.tl).await).await;
    assert!(types.contains("Cita medica"));
}
