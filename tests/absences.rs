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
    assert!(balances.contains(">20 d</td>"));
    assert!(balances.contains(">5 d</td>"));

    let id = latest_absence(&pool).await;
    let inbox = body_text(get_as(session.app.clone(), "/absences/inbox", &session.tl).await).await;
    assert!(inbox.contains("Viaje familiar"));
    assert!(inbox.contains(
        "data-label=\"Cupo\">20 d</td>\n    <td class=\"num\" data-label=\"Usado\">0 d</td>\n    <td class=\"num\" data-label=\"Saldo tras aprobar\">15 d</td>"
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
    assert!(balances.contains(">15 d</td>"));
    assert!(balances.contains(">0 d</td>"));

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
    assert!(balances.contains(">20 d</td>"));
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
        "2027-01-11",
        "2027-01-11",
        "approved",
        "Nota privada de Beto",
    )
    .await;
    let path = "/calendar/day?date=2027-01-11";

    let manager = body_text(get_as(session.app.clone(), path, &session.manager).await).await;
    assert!(manager.contains("Ana Dev"));
    assert!(manager.contains("Beto Dev"));
    assert!(!manager.contains("Nota privada"));

    let dev = body_text(get_as(session.app.clone(), path, &session.dev_a).await).await;
    assert!(dev.contains("Nota privada de Ana"));
    assert!(!dev.contains("Beto Dev"));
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
    assert!(
        body_text(overlap)
            .await
            .contains("Se cruza con otra ausencia pendiente o aprobada")
    );

    let foreign = post_form(
        session.app.clone(),
        &format!("/absences/{pending}/delete"),
        &[],
        Some(&session.dev_b),
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

    let deleted = post_form(
        session.app.clone(),
        &format!("/absences/{pending}/delete"),
        &[],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::SEE_OTHER);
    let left: i64 = sqlx::query_scalar("select count(*) from absences where id = $1")
        .bind(pending)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);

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
        &format!("/absences/{second}/delete"),
        &[],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);

    let cancelled = post_form(
        session.app.clone(),
        &format!("/absences/{second}/delete"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(cancelled.status(), StatusCode::SEE_OTHER);
    let status: String = sqlx::query_scalar("select status from absences where id = $1")
        .bind(second)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");

    let again = post_form(
        session.app.clone(),
        &format!("/absences/{second}/delete"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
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
async fn early_is_requested_as_half_or_full_day(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let early = type_id(&pool, "early").await.to_string();
    let request =
        |start: &'static str, end: &'static str, extra: Vec<(&'static str, &'static str)>| {
            let early = early.clone();
            let app = session.app.clone();
            let cookie = session.dev_a.clone();
            async move {
                let mut form = vec![
                    ("absence_type_id", early.as_str()),
                    ("start_date", start),
                    ("end_date", end),
                    ("note", ""),
                ];
                form.extend(extra);
                post_form(app, "/absences", &form, Some(&cookie)).await
            }
        };
    let measure: (String, String) =
        sqlx::query_as("select unit, measure from absence_types where code = 'early'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(measure, ("day".to_string(), "days".to_string()));

    assert_eq!(
        request(
            "2027-01-12",
            "",
            vec![
                ("hours_mode", "on"),
                ("start_time", "09:00"),
                ("end_time", "11:00")
            ]
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request("2027-01-12", "2027-01-13", vec![("duration", "half")])
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request("2027-01-12", "", vec![("duration", "half")])
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        request("2027-02-10", "", vec![("duration", "full")])
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let rows: Vec<(String, bool, Option<f64>)> = sqlx::query_as(
        "select unit, half_day, hours::float8 from absences where user_id = $1 order by start_date",
    )
    .bind(seeded.dev_a)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("day".to_string(), true, None),
            ("day".to_string(), false, None)
        ]
    );

    let inbox = body_text(get_as(session.app.clone(), "/absences/inbox", &session.tl).await).await;
    assert!(inbox.contains("medio día"));
    assert!(inbox.contains(">0,5 d</td>") && inbox.contains(">1 d</td>"));

    let half: i64 = sqlx::query_scalar("select id from absences where half_day")
        .fetch_one(&pool)
        .await
        .unwrap();
    let approved = post_form(
        session.app.clone(),
        &format!("/absences/{half}/approve"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert!(approved.status().is_success());
    let used: f64 = sqlx::query_scalar(
        "select absence_usage($1, (select id from absence_types where code = 'early'), 'approved', '2027-01-01', '2027-01-31')::float8",
    )
    .bind(seeded.dev_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(used, 0.5);
    let mine = body_text(get_as(session.app.clone(), "/absences", &session.dev_a).await).await;
    assert!(mine.contains("medio día"));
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
        "/holidays",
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
    assert!(balances.contains(">4 d</td>"));
    assert!(balances.contains(">16 d</td>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_marks_and_removes_holidays_and_everyone_sees_them(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let added = post_form(
        session.app.clone(),
        "/holidays",
        &[
            ("country_code", "gt"),
            ("day", "2027-09-15"),
            ("name", "Independencia"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(common::location(&added).as_deref(), Some("/?month=2027-09"));

    let duplicate = post_form(
        session.app.clone(),
        "/holidays",
        &[
            ("country_code", "GT"),
            ("day", "2027-09-15"),
            ("name", "Otra vez"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(duplicate)
            .await
            .contains("Ya hay un festivo marcado ese día para ese país")
    );

    for cookie in [&session.tl, &session.manager, &session.dev_a] {
        let page = get_as(session.app.clone(), "/calendar/day?date=2027-09-15", cookie).await;
        assert_eq!(page.status(), StatusCode::OK);
        assert!(body_text(page).await.contains("Independencia"));
    }
    let month =
        body_text(get_as(session.app.clone(), "/?month=2027-09", &session.dev_a).await).await;
    assert!(month.contains("Independencia · GT"));

    let removed = post_form(
        session.app.clone(),
        "/holidays/GT/2027-09-15/delete",
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(removed.status(), StatusCode::SEE_OTHER);
    let page = body_text(
        get_as(
            session.app.clone(),
            "/calendar/day?date=2027-09-15",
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
    let routes: [(&str, &[(&str, &str)]); 4] = [
        (
            "/holidays",
            &[("country_code", "GT"), ("day", "2027-09-15"), ("name", "X")],
        ),
        ("/holidays/GT/2027-09-15/delete", &[]),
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
async fn calendar_shows_the_day_and_the_rail_counts_pending_requests(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    insert_absence(
        &pool,
        seeded.dev_a,
        "permission",
        "2027-03-10",
        "2027-03-10",
        "approved",
        "Nota de hoy",
    )
    .await;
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
    let path = "/calendar/day?date=2027-03-10";

    let tl_home = body_text(get_as(session.app.clone(), "/", &session.tl).await).await;
    assert!(tl_home.contains("aria-label=\"1 pendientes\""));
    let tl = body_text(get_as(session.app.clone(), path, &session.tl).await).await;
    assert!(tl.contains("Ana Dev · Permiso"));
    assert!(tl.contains("Nota de hoy"));

    let manager_home = body_text(get_as(session.app.clone(), "/", &session.manager).await).await;
    assert!(!manager_home.contains("pendientes\""));
    let manager = body_text(get_as(session.app.clone(), path, &session.manager).await).await;
    assert!(manager.contains("Ana Dev · Permiso"));
    assert!(!manager.contains("Nota de hoy"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tl_manages_types_quotas_and_countries(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let created = post_form(
        session.app.clone(),
        "/admin/absence-types",
        &[
            ("name", "Cita médica"),
            ("measure", "hours"),
            ("quota_period", "month"),
            ("color", "coral"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let row: (String, String, String) =
        sqlx::query_as("select code, unit, color from absence_types where name = 'Cita médica'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row, ("cita_medica".into(), "hour".into(), "coral".into()));

    let bad = post_form(
        session.app.clone(),
        "/admin/absence-types",
        &[
            ("name", "123"),
            ("measure", "days"),
            ("quota_period", "year"),
            ("color", "teal"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(bad)
            .await
            .contains("El nombre debe incluir letras")
    );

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
    let page = body_text(get_as(session.app.clone(), "/admin/quotas", &session.tl).await).await;
    assert!(page.contains("15 días"));
    assert!(page.contains("Ana Dev"));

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
    assert!(types.contains("Cita médica"));
    assert!(types.contains("Horas"));
}

fn row_of<'a>(page: &'a str, person: &str) -> &'a str {
    page.split("<tr>")
        .find(|row| row.contains(person))
        .unwrap_or_else(|| panic!("no row for {person}"))
}

fn section<'a>(page: &'a str, title: &str) -> &'a str {
    let start = page.find(&format!("<h2>{title}</h2>")).unwrap();
    let rest = &page[start..];
    rest.find("</section>").map_or(rest, |end| &rest[..end])
}

#[sqlx::test(migrations = "./migrations")]
async fn team_balances_show_early_by_month_vacation_by_year_and_permissions_without_balance(
    pool: PgPool,
) {
    let (session, seeded) = setup(&pool).await;
    set_quota(&pool, seeded.dev_a, "vacation", "2027-01-01", "15").await;
    let ana = seeded.dev_a;
    insert_absence(
        &pool,
        ana,
        "early",
        "2027-01-15",
        "2027-01-15",
        "approved",
        "",
    )
    .await;
    insert_absence(
        &pool,
        ana,
        "early",
        "2027-02-12",
        "2027-02-12",
        "approved",
        "",
    )
    .await;
    insert_absence(
        &pool,
        seeded.dev_b,
        "early",
        "2027-01-22",
        "2027-01-22",
        "pending",
        "",
    )
    .await;
    insert_absence(
        &pool,
        ana,
        "vacation",
        "2027-06-07",
        "2027-06-08",
        "approved",
        "",
    )
    .await;
    insert_absence(
        &pool,
        ana,
        "permission",
        "2027-01-11",
        "2027-01-11",
        "approved",
        "",
    )
    .await;
    insert_absence(
        &pool,
        ana,
        "permission",
        "2027-02-08",
        "2027-02-08",
        "approved",
        "",
    )
    .await;
    insert_absence(
        &pool,
        ana,
        "permission",
        "2027-01-20",
        "2027-01-20",
        "pending",
        "",
    )
    .await;

    let january = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027&month=1",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(january.contains("Enero 2027 · Early por mes"));
    let early = section(&january, "Early");
    let approved = row_of(early, "Ana Dev");
    assert!(approved.contains(">15 ene</td>"));
    assert!(approved.contains(">Día completo</td>"));
    assert!(approved.contains("is-green\">Aprobado"));
    let pending = row_of(early, "Beto Dev");
    assert!(pending.contains(">22 ene</td>"));
    assert!(pending.contains("is-amber\">Pendiente"));
    let free = row_of(early, "Tina Lead");
    assert!(free.contains("is-teal\">Disponible"));
    assert!(free.contains(">–</td>"));

    let vacation = row_of(section(&january, "Vacaciones"), "Ana Dev");
    assert!(vacation.contains(">15 d</td>"));
    assert!(vacation.contains(">2 d</td>"));
    assert!(vacation.contains(">13 d</td>"));
    let without_quota = row_of(section(&january, "Vacaciones"), "Beto Dev");
    assert!(without_quota.contains(">Sin cupo</td>"));

    let permissions = section(&january, "Permisos");
    assert!(permissions.contains("<th scope=\"col\" class=\"num\">Enero</th>"));
    assert!(permissions.contains("Año 2027"));
    let ana_permissions = row_of(permissions, "Ana Dev");
    assert!(ana_permissions.contains("data-label=\"Enero\">1 d</td>"));
    assert!(ana_permissions.contains("data-label=\"Año 2027\">2 d</td>"));
    assert!(ana_permissions.contains("data-label=\"Pendiente\">1 d</td>"));
    assert!(!january.contains("Otros tipos"));

    let february = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027&month=2",
            &session.manager,
        )
        .await,
    )
    .await;
    let early = section(&february, "Early");
    assert!(row_of(early, "Ana Dev").contains(">12 feb</td>"));
    assert!(row_of(early, "Beto Dev").contains("is-teal\">Disponible"));
    let ana_permissions = row_of(section(&february, "Permisos"), "Ana Dev");
    assert!(ana_permissions.contains("data-label=\"Febrero\">1 d</td>"));
    assert!(ana_permissions.contains("data-label=\"Pendiente\">0 d</td>"));
    assert!(row_of(section(&february, "Vacaciones"), "Ana Dev").contains(">13 d</td>"));

    let default_month = get_as(session.app.clone(), "/absences/balances", &session.tl).await;
    assert_eq!(default_month.status(), StatusCode::OK);
    let invalid = get_as(
        session.app.clone(),
        "/absences/balances?year=2027&month=13",
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn custom_types_appear_in_the_team_balances_with_their_own_period(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    sqlx::query(
        "insert into absence_types (code, name, unit, measure, quota_period)
         values ('study', 'Estudio', 'day', 'days', 'month')",
    )
    .execute(&pool)
    .await
    .unwrap();
    set_quota(&pool, seeded.dev_a, "study", "2027-01-01", "2").await;
    insert_absence(
        &pool,
        seeded.dev_a,
        "study",
        "2027-01-12",
        "2027-01-12",
        "approved",
        "",
    )
    .await;
    let page = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027&month=1",
            &session.tl,
        )
        .await,
    )
    .await;
    let others = section(&page, "Otros tipos");
    let row = row_of(others, "Ana Dev");
    assert!(row.contains("Estudio"));
    assert!(row.contains(">2 d</td>") && row.contains(">1 d</td>"));
}

async fn request_early(
    session: &Session,
    cookie: &str,
    early: &str,
    date: &str,
    person: Option<&str>,
) -> axum::http::Response<axum::body::Body> {
    let mut form = vec![
        ("absence_type_id", early),
        ("start_date", date),
        ("end_date", ""),
        ("duration", "half"),
        ("note", ""),
    ];
    if let Some(person) = person {
        form.push(("user_id", person));
    }
    post_form(session.app.clone(), "/absences", &form, Some(cookie)).await
}

#[sqlx::test(migrations = "./migrations")]
async fn a_second_early_in_the_same_month_is_rejected(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let early = type_id(&pool, "early").await.to_string();

    let first = request_early(&session, &session.dev_a, &early, "2027-03-02", None).await;
    assert_eq!(first.status(), StatusCode::SEE_OTHER);
    let second = request_early(&session, &session.dev_a, &early, "2027-03-20", None).await;
    assert_eq!(second.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(second)
            .await
            .contains("Ya hay un early en ese mes")
    );
    let next_month = request_early(&session, &session.dev_a, &early, "2027-04-20", None).await;
    assert_eq!(next_month.status(), StatusCode::SEE_OTHER);

    let multi_day = post_form(
        session.app.clone(),
        "/absences",
        &[
            ("absence_type_id", &early),
            ("start_date", "2027-05-03"),
            ("end_date", "2027-05-04"),
            ("note", ""),
        ],
        Some(&session.dev_a),
    )
    .await;
    assert_eq!(multi_day.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(multi_day)
            .await
            .contains("El early se registra en un solo día")
    );

    let other = seeded.dev_b.to_string();
    let for_other = request_early(&session, &session.tl, &early, "2027-03-09", Some(&other)).await;
    assert_eq!(for_other.status(), StatusCode::SEE_OTHER);
    let again = request_early(&session, &session.tl, &early, "2027-03-23", Some(&other)).await;
    assert_eq!(again.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(again)
            .await
            .contains("Ya hay un early en ese mes")
    );

    insert_absence(
        &pool,
        seeded.dev_a,
        "early",
        "2027-06-04",
        "2027-06-04",
        "cancelled",
        "",
    )
    .await;
    let after_cancel = request_early(&session, &session.dev_a, &early, "2027-06-18", None).await;
    assert_eq!(after_cancel.status(), StatusCode::SEE_OTHER);
}

#[sqlx::test(migrations = "./migrations")]
async fn editing_an_early_cannot_move_it_into_a_month_that_has_one(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let early = type_id(&pool, "early").await.to_string();
    insert_absence(
        &pool,
        seeded.dev_a,
        "early",
        "2027-03-02",
        "2027-03-02",
        "pending",
        "",
    )
    .await;
    let april = insert_absence(
        &pool,
        seeded.dev_a,
        "early",
        "2027-04-06",
        "2027-04-06",
        "pending",
        "",
    )
    .await;
    let path = format!("/absences/{april}");
    let edit = |date: &'static str, note: &'static str| {
        let early = early.clone();
        let path = path.clone();
        let app = session.app.clone();
        let cookie = session.dev_a.clone();
        async move {
            post_form(
                app,
                &path,
                &[
                    ("absence_type_id", early.as_str()),
                    ("start_date", date),
                    ("end_date", ""),
                    ("duration", "half"),
                    ("note", note),
                ],
                Some(&cookie),
            )
            .await
        }
    };
    let moved = edit("2027-03-25", "").await;
    assert_eq!(moved.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(moved)
            .await
            .contains("Ya hay un early en ese mes")
    );
    assert_eq!(
        edit("2027-04-07", "nota").await.status(),
        StatusCode::SEE_OTHER
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn the_database_refuses_a_second_early_in_a_month(pool: PgPool) {
    let (_, seeded) = setup(&pool).await;
    insert_absence(
        &pool,
        seeded.dev_a,
        "early",
        "2027-03-02",
        "2027-03-02",
        "pending",
        "",
    )
    .await;
    let second = sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date)
         select $1, id, unit, '2027-03-30', '2027-03-30' from absence_types where code = 'early'",
    )
    .bind(seeded.dev_a)
    .execute(&pool)
    .await;
    let error = second.unwrap_err();
    let constraint = error
        .as_database_error()
        .and_then(|database| database.constraint().map(str::to_string));
    assert_eq!(constraint.as_deref(), Some("absences_one_early_per_month"));
    insert_absence(
        &pool,
        seeded.dev_a,
        "early",
        "2027-04-02",
        "2027-04-02",
        "pending",
        "",
    )
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn quotas_do_not_offer_or_accept_early_and_permission(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let form = body_text(get_as(session.app.clone(), "/admin/quotas/new", &session.tl).await).await;
    assert!(form.contains("Vacaciones"));
    assert!(!form.contains("Early"));
    assert!(!form.contains("Permiso"));
    let user = seeded.dev_a.to_string();
    for code in ["early", "permission"] {
        let id = type_id(&pool, code).await.to_string();
        let response = post_form(
            session.app.clone(),
            "/admin/quotas",
            &[
                ("user_id", &user),
                ("absence_type_id", &id),
                ("period_start", "2027-01-01"),
                ("amount", "3"),
            ],
            Some(&session.tl),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{code}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn my_balances_show_one_early_per_month_and_no_permission_row(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let today: time::Date = sqlx::query_scalar("select current_date")
        .fetch_one(&pool)
        .await
        .unwrap();
    let day = format!("{}-{:02}-10", today.year(), u8::from(today.month()));
    insert_absence(&pool, seeded.dev_a, "early", &day, &day, "approved", "").await;
    let page = body_text(get_as(session.app.clone(), "/absences", &session.dev_a).await).await;
    let balances = section_before(&page, "Solicitudes");
    let early = row_of(balances, "Early");
    assert!(early.contains(">1 d</td>"));
    assert!(!balances.contains("Permiso"));
}

fn section_before<'a>(page: &'a str, title: &str) -> &'a str {
    let end = page.find(&format!("<h2>{title}</h2>")).unwrap();
    &page[..end]
}
