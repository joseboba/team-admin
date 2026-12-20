mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get, get_as, htmx_post, login, post_form};
use sqlx::PgPool;

struct Session {
    app: Router,
    tl: String,
    dev_a: String,
}

async fn setup(pool: &PgPool) -> (Session, Seeded) {
    let seeded = common::seed_users(pool).await;
    let app = common::test_app(pool.clone()).await;
    let session = Session {
        tl: login(app.clone(), "tl@test.local", PASSWORD).await,
        dev_a: login(app.clone(), "dev.a@test.local", PASSWORD).await,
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

async fn set_quota(pool: &PgPool, user: i64, code: &str, period: &str, amount: &str) {
    sqlx::query(
        "insert into absence_quotas (user_id, absence_type_id, period_start, amount)
         values ($1, $2, $3::date, $4::text::numeric)",
    )
    .bind(user)
    .bind(type_id(pool, code).await)
    .bind(period)
    .bind(amount)
    .execute(pool)
    .await
    .unwrap();
}

async fn request_hours(
    session: &Session,
    pool: &PgPool,
    code: &str,
    day: &str,
    from: &str,
    to: &str,
) -> axum::http::Response<axum::body::Body> {
    let id = type_id(pool, code).await.to_string();
    post_form(
        session.app.clone(),
        "/absences",
        &[
            ("absence_type_id", &id),
            ("start_date", day),
            ("end_date", "2027-12-31"),
            ("hours_mode", "on"),
            ("start_time", from),
            ("end_time", to),
        ],
        Some(&session.dev_a),
    )
    .await
}

async fn approve_latest(session: &Session, pool: &PgPool) {
    let id: i64 = sqlx::query_scalar("select max(id) from absences")
        .fetch_one(pool)
        .await
        .unwrap();
    let response = post_form(
        session.app.clone(),
        &format!("/absences/{id}/approve"),
        &[],
        Some(&session.tl),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

async fn make_early_hourly(pool: &PgPool) {
    sqlx::query("update absence_types set unit = 'hour', measure = 'hours' where code = 'early'")
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn an_absence_by_hours_is_one_day_with_computed_hours(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    sqlx::query("update absence_types set measure = 'both' where code = 'permission'")
        .execute(&pool)
        .await
        .unwrap();

    let response = request_hours(
        &session,
        &pool,
        "permission",
        "2027-03-10",
        "09:00",
        "10:30",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let row: (String, String, String, f64, String, String) = sqlx::query_as(
        "select unit, start_date::text, end_date::text, hours::float8, start_time::text, end_time::text
         from absences where user_id = $1",
    )
    .bind(seeded.dev_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "hour".into(),
            "2027-03-10".into(),
            "2027-03-10".into(),
            1.5,
            "09:00:00".into(),
            "10:30:00".into()
        )
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn hours_are_validated_against_the_day_and_the_type(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    sqlx::query("update absence_types set measure = 'both' where code = 'permission'")
        .execute(&pool)
        .await
        .unwrap();

    let too_long = request_hours(
        &session,
        &pool,
        "permission",
        "2027-03-10",
        "08:00",
        "17:00",
    )
    .await;
    assert_eq!(too_long.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(too_long)
            .await
            .contains("no puede superar la jornada de 8 horas")
    );

    let backwards = request_hours(
        &session,
        &pool,
        "permission",
        "2027-03-10",
        "11:00",
        "10:00",
    )
    .await;
    assert_eq!(backwards.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(backwards)
            .await
            .contains("La hora final debe ser posterior a la inicial")
    );

    let days_only =
        request_hours(&session, &pool, "vacation", "2027-03-10", "09:00", "10:00").await;
    assert_eq!(days_only.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(days_only)
            .await
            .contains("Este tipo solo se mide en días")
    );

    make_early_hourly(&pool).await;
    let id = type_id(&pool, "early").await.to_string();
    let hours_only = htmx_post(
        session.app.clone(),
        "/absences",
        &[
            ("absence_type_id", &id),
            ("start_date", "2027-03-10"),
            ("start_time", ""),
            ("end_time", ""),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(hours_only.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(hours_only).await;
    assert!(body.contains("id=\"e-start_time\""));
    assert!(body.contains("id=\"e-end_time\""));
    assert!(
        body.contains("class=\"byh\" type=\"checkbox\" name=\"hours_mode\" value=\"on\" checked")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn hours_count_an_eighth_of_a_day_in_day_quotas_and_stay_hours_in_hour_quotas(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    sqlx::query("update absence_types set measure = 'both' where code = 'permission'")
        .execute(&pool)
        .await
        .unwrap();
    set_quota(&pool, seeded.dev_a, "permission", "2027-01-01", "10").await;
    make_early_hourly(&pool).await;
    set_quota(&pool, seeded.dev_a, "early", "2027-03-01", "6").await;

    request_hours(
        &session,
        &pool,
        "permission",
        "2027-03-10",
        "09:00",
        "13:00",
    )
    .await;
    let inbox = body_text(get_as(session.app.clone(), "/absences/inbox", &session.tl).await).await;
    assert!(inbox.contains(">0,5 d</td>"));
    assert!(inbox.contains(">9,5 d</td>"));
    approve_latest(&session, &pool).await;

    request_hours(&session, &pool, "early", "2027-03-11", "14:00", "16:00").await;
    approve_latest(&session, &pool).await;

    let page = body_text(
        get_as(
            session.app.clone(),
            "/absences/balances?year=2027&month=3",
            &session.tl,
        )
        .await,
    )
    .await;
    let permission_row = page
        .split("<tr>")
        .find(|row| row.contains("data-label=\"Marzo\"") && row.contains("Ana Dev"))
        .unwrap();
    assert!(permission_row.contains("data-label=\"Marzo\">0,5 d</td>"));
    assert!(permission_row.contains("data-label=\"Año 2027\">0,5 d</td>"));
    let early: i64 = sqlx::query_scalar(
        "select absence_usage($1, (select id from absence_types where code = 'early'), 'approved', '2027-03-01', '2027-03-31')::float8",
    )
    .bind(seeded.dev_a)
    .fetch_one(&pool)
    .await
    .map(|value: f64| value as i64)
    .unwrap();
    assert_eq!(early, 2);

    let mine = body_text(get_as(session.app.clone(), "/absences", &session.dev_a).await).await;
    assert!(mine.contains("11 mar 2027 · 14:00 a 16:00 (2 h)"));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_database_rejects_a_unit_the_type_does_not_measure(pool: PgPool) {
    let (_, seeded) = setup(&pool).await;
    make_early_hourly(&pool).await;
    let vacation = type_id(&pool, "vacation").await;
    let result = sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours)
         values ($1, $2, 'hour', '2027-03-10', '2027-03-10', 2)",
    )
    .bind(seeded.dev_a)
    .bind(vacation)
    .execute(&pool)
    .await;
    let error = result.unwrap_err();
    let constraint = error
        .as_database_error()
        .and_then(|database| database.constraint().map(str::to_string));
    assert_eq!(constraint.as_deref(), Some("absences_unit_matches_type"));

    let early = type_id(&pool, "early").await;
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours)
         values ($1, $2, 'hour', '2027-03-10', '2027-03-10', 2)",
    )
    .bind(seeded.dev_a)
    .bind(early)
    .execute(&pool)
    .await
    .unwrap();
    let narrowed =
        sqlx::query("update absence_types set measure = 'days', unit = 'day' where id = $1")
            .bind(early)
            .execute(&pool)
            .await;
    assert!(narrowed.is_err());
}

async fn insert_absence(pool: &PgPool, user: i64, code: &str, status: &str, color: Option<&str>) {
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, color,
            decided_by, decided_at)
         select $1, t.id, t.unit, '2027-03-10', '2027-03-10', $3, $4,
            case when $3 = 'approved' then (select id from users where role = 'tl') end,
            case when $3 = 'approved' then now() end
         from absence_types t where t.code = $2",
    )
    .bind(user)
    .bind(code)
    .bind(status)
    .bind(color)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn absences_take_the_type_color_unless_they_carry_their_own(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    insert_absence(&pool, seeded.dev_a, "vacation", "approved", None).await;
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-teal\" title=\"Ana Dev · Vacaciones\""));

    sqlx::query("update absence_types set color = 'violet' where code = 'vacation'")
        .execute(&pool)
        .await
        .unwrap();
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-violet\" title=\"Ana Dev · Vacaciones\""));

    sqlx::query("update absences set color = 'coral'")
        .execute(&pool)
        .await
        .unwrap();
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-coral\" title=\"Ana Dev · Vacaciones\""));
    let panel = body_text(
        get_as(
            session.app.clone(),
            "/calendar/day?date=2027-03-10",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(panel.contains("class=\"item c-coral\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn pending_is_told_by_outline_not_by_color(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    insert_absence(&pool, seeded.dev_a, "vacation", "pending", None).await;
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-teal pend\""));
    let panel = body_text(
        get_as(
            session.app.clone(),
            "/calendar/day?date=2027-03-10",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(panel.contains("class=\"item c-teal pend\""));
    assert!(panel.contains("<span class=\"chip is-amber\">Pendiente</span>"));

    sqlx::query("update absences set status = 'approved', decided_by = $1, decided_at = now()")
        .bind(seeded.tl)
        .execute(&pool)
        .await
        .unwrap();
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-teal\""));
    assert!(!month.contains("c-teal pend"));
}

#[sqlx::test(migrations = "./migrations")]
async fn holidays_default_to_violet_and_accept_their_own_color(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    sqlx::query(
        "insert into holidays (country_code, day, name) values ('GT', '2027-03-10', 'Dia propio')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-violet\" title=\"Dia propio\""));

    let saved = htmx_post(
        session.app.clone(),
        "/holidays/GT/2027-03-10",
        &[
            ("country_code", "GT"),
            ("day", "2027-03-10"),
            ("name", "Dia propio"),
            ("color", "green"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-green\" title=\"Dia propio\""));

    let invalid = htmx_post(
        session.app.clone(),
        "/holidays/GT/2027-03-10",
        &[
            ("country_code", "GT"),
            ("day", "2027-03-10"),
            ("name", "Dia propio"),
            ("color", "magenta"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(invalid).await.contains("El color no es válido"));
}

#[sqlx::test(migrations = "./migrations")]
async fn deliverables_use_amber_coral_and_green_until_they_pick_a_color(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let open: i64 = sqlx::query_scalar(
        "insert into deliverables (title, owner_id, status, committed_date, internal_date)
         values ('Abierto', $1, 'in_progress', '2027-03-12', '2027-03-10') returning id",
    )
    .bind(seeded.dev_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into deliverables (title, owner_id, status, committed_date, delivered_on)
         values ('Hecho', $1, 'delivered', '2027-03-15', '2027-03-11')",
    )
    .bind(seeded.dev_a)
    .execute(&pool)
    .await
    .unwrap();

    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert!(month.contains("class=\"ev c-coral\" title=\"Abierto\""));
    assert!(month.contains("class=\"ev c-amber\" title=\"Abierto\""));
    assert!(month.contains("class=\"ev c-green\" title=\"Hecho\""));

    sqlx::query("update deliverables set color = 'violet' where id = $1")
        .bind(open)
        .execute(&pool)
        .await
        .unwrap();
    let month = body_text(get_as(session.app.clone(), "/?month=2027-03", &session.tl).await).await;
    assert_eq!(
        month
            .matches("class=\"ev c-violet\" title=\"Abierto\"")
            .count(),
        2
    );
    assert!(!month.contains("c-coral\" title=\"Abierto\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn colors_come_from_the_fixed_palette(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let bad_type = htmx_post(
        session.app.clone(),
        "/admin/absence-types",
        &[
            ("name", "Otro"),
            ("measure", "days"),
            ("quota_period", "year"),
            ("color", "magenta"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(bad_type.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(bad_type).await.contains("id=\"e-color\""));

    let id = type_id(&pool, "vacation").await.to_string();
    let bad_absence = htmx_post(
        session.app.clone(),
        "/absences",
        &[
            ("absence_type_id", &id),
            ("start_date", "2027-03-10"),
            ("color", "magenta"),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(bad_absence.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let direct = sqlx::query("update absence_types set color = 'magenta'")
        .execute(&pool)
        .await;
    assert!(direct.is_err());

    let css = body_text(get(session.app.clone(), "/static/app.css").await).await;
    for color in ["teal", "amber", "coral", "green", "violet", "slate"] {
        assert!(
            css.contains(&format!(".c-{color} {{ --c: var(--{color}); }}")),
            "{color}"
        );
    }
}
