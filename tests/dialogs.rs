mod common;

use axum::Router;
use axum::http::StatusCode;
use common::{PASSWORD, Seeded, body_text, get_as, header, htmx_get, htmx_post, login, post_form};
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

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn type_id(pool: &PgPool, code: &str) -> i64 {
    sqlx::query_scalar("select id from absence_types where code = $1")
        .bind(code)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn insert_absence(pool: &PgPool, user: i64, code: &str, day: &str, status: &str) -> i64 {
    let decided = status == "approved";
    sqlx::query_scalar(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, status,
            decided_by, decided_at)
         select $1, t.id, 'day', $3::date, $3::date, $4,
            case when $5 then (select id from users where role = 'tl') end,
            case when $5 then now() end
         from absence_types t where t.code = $2
         returning id",
    )
    .bind(user)
    .bind(code)
    .bind(day)
    .bind(status)
    .bind(decided)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn insert_deliverable(pool: &PgPool, title: &str, jira_key: Option<&str>) -> i64 {
    sqlx::query_scalar(
        "insert into deliverables (title, jira_key, status) values ($1, $2, 'todo') returning id",
    )
    .bind(title)
    .bind(jira_key)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn form_dialogs_are_partials_for_htmx_and_pages_without_it(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    for path in [
        "/admin/users/new",
        "/admin/absence-types/new",
        "/admin/quotas/new",
        "/admin/countries/new",
        "/releases/new",
        "/deliverables/new",
        "/holidays/new",
        "/absences/new",
    ] {
        let partial = htmx_get(session.app.clone(), path, &session.tl).await;
        assert_eq!(partial.status(), StatusCode::OK, "{path}");
        let partial = body_text(partial).await;
        assert!(partial.contains("<form method=\"post\""), "{path}");
        assert!(partial.contains("class=\"mform\""), "{path}");
        assert!(!partial.contains("<html"), "{path}");
        assert!(!partial.contains("<aside"), "{path}");

        let page = body_text(get_as(session.app.clone(), path, &session.tl).await).await;
        assert!(page.contains("<html"), "{path}");
        assert!(page.contains("<aside class=\"rail\""), "{path}");
        assert!(page.contains("<form method=\"post\""), "{path}");
        assert!(page.contains("class=\"form-card\""), "{path}");
    }
    let host = body_text(get_as(session.app.clone(), "/admin/users", &session.tl).await).await;
    assert!(host.contains("<dialog id=\"modal\""));
    assert!(host.contains("id=\"modal-body\""));
    assert!(host.contains("<div class=\"snack\" id=\"snack\""));
    assert!(host.contains("responseHandling"));
    assert!(host.contains("\"code\":\"422\",\"swap\":true"));
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_errors_are_redrawn_inside_the_dialog_with_a_422(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let invalid = htmx_post(
        session.app.clone(),
        "/admin/users",
        &[
            ("name", ""),
            ("email", "no-es-correo"),
            ("role", "dev"),
            ("specialty", ""),
            ("country_code", "GT"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(invalid).await;
    assert!(body.contains("<form method=\"post\" action=\"/admin/users\""));
    assert!(!body.contains("<html"));
    assert!(body.contains("<small class=\"err\" id=\"e-name\">El nombre es obligatorio"));
    assert!(
        body.contains("<small class=\"err\" id=\"e-email\">El correo no tiene un formato válido")
    );
    assert!(body.contains("aria-invalid=\"true\""));
    assert!(body.contains("value=\"no-es-correo\""));
    assert_eq!(count(&pool, "select count(*) from users").await, 4);

    let page = post_form(
        session.app.clone(),
        "/admin/users",
        &[
            ("name", ""),
            ("email", "x"),
            ("role", "dev"),
            ("specialty", ""),
            ("country_code", "GT"),
        ],
        Some(&session.tl),
    )
    .await;
    assert_eq!(page.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(page).await.contains("<html"));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_saved_form_answers_with_trigger_headers_and_no_body_swap(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let saved = htmx_post(
        session.app.clone(),
        "/admin/countries",
        &[("code", "SV"), ("name", "El Salvador")],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let trigger = header(&saved, "hx-trigger").unwrap();
    assert_eq!(
        trigger,
        "{\"portal:saved\":{\"message\":\"Pa\\u00eds creado\",\"close\":true}}"
    );
    assert!(trigger.is_ascii());
    assert_eq!(header(&saved, "hx-reswap").as_deref(), Some("none"));
    assert_eq!(count(&pool, "select count(*) from countries").await, 2);

    let plain = post_form(
        session.app.clone(),
        "/admin/countries",
        &[("code", "HN"), ("name", "Honduras")],
        Some(&session.tl),
    )
    .await;
    assert_eq!(plain.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        common::location(&plain).as_deref(),
        Some("/admin/countries")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn users_are_edited_in_a_dialog_and_disabled_instead_of_deleted(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let edit = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/admin/users/{}", seeded.dev_a),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(edit.contains("Editar usuario"));
    assert!(edit.contains("value=\"Ana Dev\""));

    let saved = htmx_post(
        session.app.clone(),
        &format!("/admin/users/{}", seeded.dev_a),
        &[
            ("name", "Ana Desarrolladora"),
            ("email", "dev.a@test.local"),
            ("role", "dev"),
            ("specialty", "Flutter"),
            ("country_code", "GT"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let name: String = sqlx::query_scalar("select name from users where id = $1")
        .bind(seeded.dev_a)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "Ana Desarrolladora");

    let confirm = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/admin/users/{}/disable", seeded.dev_b),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(confirm.contains("¿Deshabilitar a Beto Dev?"));
    assert!(confirm.contains(">Deshabilitar</button>"));
    assert!(confirm.contains(">Conservar</a>"));

    let disabled = htmx_post(
        session.app.clone(),
        &format!("/admin/users/{}/active", seeded.dev_b),
        &[("active", "false")],
        &session.tl,
    )
    .await;
    assert_eq!(disabled.status(), StatusCode::OK);
    assert_eq!(
        count(&pool, "select count(*) from users where not active").await,
        1
    );
    assert_eq!(count(&pool, "select count(*) from users").await, 4);

    let list = body_text(get_as(session.app.clone(), "/admin/users", &session.tl).await).await;
    assert!(list.contains("Inactivo"));
    assert!(list.contains("aria-label=\"Habilitar a Beto Dev\""));
    assert!(list.contains("aria-label=\"Deshabilitar a Ana Desarrolladora\""));
    assert!(list.contains("aria-label=\"Editar a Ana Desarrolladora\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn absence_types_are_deleted_only_without_absences_and_deactivated_otherwise(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    insert_absence(&pool, seeded.dev_a, "permission", "2027-03-10", "approved").await;
    let permission = type_id(&pool, "permission").await;
    let vacation = type_id(&pool, "vacation").await;

    let used = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/admin/absence-types/{permission}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(used.contains("¿Desactivar Permiso?"));
    assert!(used.contains(">Desactivar</button>"));
    let unused = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/admin/absence-types/{vacation}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(unused.contains("¿Eliminar Vacaciones?"));
    assert!(unused.contains(">Eliminar</button>"));

    let deactivated = htmx_post(
        session.app.clone(),
        &format!("/admin/absence-types/{permission}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert!(
        header(&deactivated, "hx-trigger")
            .unwrap()
            .contains("desactivado")
    );
    let active: bool = sqlx::query_scalar("select active from absence_types where id = $1")
        .bind(permission)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!active);
    assert_eq!(count(&pool, "select count(*) from absences").await, 1);

    sqlx::query("insert into absence_quotas (user_id, absence_type_id, period_start, amount) values ($1, $2, '2027-01-01', 20)")
        .bind(seeded.dev_a)
        .bind(vacation)
        .execute(&pool)
        .await
        .unwrap();
    let deleted = htmx_post(
        session.app.clone(),
        &format!("/admin/absence-types/{vacation}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert!(
        header(&deleted, "hx-trigger")
            .unwrap()
            .contains("eliminado")
    );
    assert_eq!(
        count(
            &pool,
            "select count(*) from absence_types where code = 'vacation'"
        )
        .await,
        0
    );
    assert_eq!(count(&pool, "select count(*) from absence_quotas").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn absence_types_are_edited_with_color_measure_and_guards(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let permission = type_id(&pool, "permission").await;
    let early = type_id(&pool, "early").await;
    insert_absence(&pool, seeded.dev_a, "permission", "2027-03-10", "approved").await;

    let edit = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/admin/absence-types/{permission}/edit"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(edit.contains("value=\"Permiso\""));
    assert!(edit.contains("<option value=\"days\" selected>"));
    assert!(edit.contains("value=\"amber\" checked"));

    let widened = htmx_post(
        session.app.clone(),
        &format!("/admin/absence-types/{permission}"),
        &[
            ("name", "Permiso personal"),
            ("measure", "both"),
            ("quota_period", "year"),
            ("color", "coral"),
            ("active", "on"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(widened.status(), StatusCode::OK);
    let row: (String, String, String) =
        sqlx::query_as("select name, measure, color from absence_types where id = $1")
            .bind(permission)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        ("Permiso personal".into(), "both".into(), "coral".into())
    );

    let unit_change = htmx_post(
        session.app.clone(),
        &format!("/admin/absence-types/{permission}"),
        &[
            ("name", "Permiso personal"),
            ("measure", "hours"),
            ("quota_period", "year"),
            ("color", "coral"),
            ("active", "on"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(unit_change.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(unit_change)
            .await
            .contains("No se puede cambiar entre horas y días")
    );

    let period_change = htmx_post(
        session.app.clone(),
        &format!("/admin/absence-types/{early}"),
        &[
            ("name", "Early"),
            ("measure", "hours"),
            ("quota_period", "year"),
            ("color", "green"),
            ("active", "on"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(period_change.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn quotas_are_edited_and_deleted(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let vacation = type_id(&pool, "vacation").await;
    sqlx::query("insert into absence_quotas (user_id, absence_type_id, period_start, amount) values ($1, $2, '2027-01-01', 20)")
        .bind(seeded.dev_a)
        .bind(vacation)
        .execute(&pool)
        .await
        .unwrap();
    let base = format!("/admin/quotas/{}/{vacation}/2027-01-01", seeded.dev_a);

    let form =
        body_text(htmx_get(session.app.clone(), &format!("{base}/edit"), &session.tl).await).await;
    assert!(form.contains("Editar cupo"));
    assert!(form.contains("value=\"20\""));

    let invalid = htmx_post(
        session.app.clone(),
        &base,
        &[("amount", "abc")],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(invalid)
            .await
            .contains("El cupo debe ser un número")
    );

    let saved = htmx_post(session.app.clone(), &base, &[("amount", "18")], &session.tl).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let amount: f64 = sqlx::query_scalar("select amount::float8 from absence_quotas")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(amount, 18.0);

    let confirm =
        body_text(htmx_get(session.app.clone(), &format!("{base}/delete"), &session.tl).await)
            .await;
    assert!(confirm.contains("¿Eliminar este cupo?"));
    let removed = htmx_post(
        session.app.clone(),
        &format!("{base}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(count(&pool, "select count(*) from absence_quotas").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn countries_in_use_are_not_deleted_and_the_dialog_explains_why(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    sqlx::query("insert into countries (code, name) values ('SV', 'El Salvador')")
        .execute(&pool)
        .await
        .unwrap();

    let renamed = htmx_post(
        session.app.clone(),
        "/admin/countries/SV",
        &[("name", "República de El Salvador")],
        &session.tl,
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);

    let blocked = body_text(
        htmx_get(
            session.app.clone(),
            "/admin/countries/GT/delete",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(blocked.contains("no se puede eliminar"));
    assert!(blocked.contains("Entendido"));
    assert!(!blocked.contains(">Eliminar</button>"));
    let refused = htmx_post(
        session.app.clone(),
        "/admin/countries/GT/delete",
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_eq!(count(&pool, "select count(*) from countries").await, 2);

    let free = body_text(
        htmx_get(
            session.app.clone(),
            "/admin/countries/SV/delete",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(free.contains(">Eliminar</button>"));
    let deleted = htmx_post(
        session.app.clone(),
        "/admin/countries/SV/delete",
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(count(&pool, "select count(*) from countries").await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn releases_are_edited_and_only_empty_ones_are_deleted(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let created = htmx_post(
        session.app.clone(),
        "/releases",
        &[("name", "R 1.0"), ("target_date", "2027-02-01")],
        &session.tl,
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let id: i64 = sqlx::query_scalar("select id from releases")
        .fetch_one(&pool)
        .await
        .unwrap();

    let invalid = htmx_post(
        session.app.clone(),
        &format!("/releases/{id}"),
        &[
            ("name", ""),
            ("target_date", "2027-02-01"),
            ("released_at", ""),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_text(invalid).await.contains("class=\"err\""));

    let saved = htmx_post(
        session.app.clone(),
        &format!("/releases/{id}"),
        &[
            ("name", "R 1.1"),
            ("target_date", "2027-02-15"),
            ("released_at", "2027-02-20"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let list = body_text(get_as(session.app.clone(), "/releases", &session.tl).await).await;
    assert!(list.contains("R 1.1"));
    assert!(list.contains("Liberado 20 feb 2027"));

    sqlx::query("insert into deliverables (title, release_id) values ('Con release', $1)")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let blocked = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/releases/{id}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(blocked.contains("no se puede eliminar"));
    assert!(blocked.contains("Tiene 1 entregables asignados"));
    let refused = htmx_post(
        session.app.clone(),
        &format!("/releases/{id}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);

    sqlx::query("delete from deliverables")
        .execute(&pool)
        .await
        .unwrap();
    let deleted = htmx_post(
        session.app.clone(),
        &format!("/releases/{id}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(count(&pool, "select count(*) from releases").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn deliverables_are_edited_and_cancelled_keeping_their_history(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let created = htmx_post(
        session.app.clone(),
        "/deliverables",
        &[
            ("title", "Modulo de pagos"),
            ("owner_id", &seeded.dev_a.to_string()),
            ("status", "todo"),
            ("committed_date", "2027-02-10"),
            ("internal_date", "2027-02-08"),
            ("color", "violet"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let id: i64 = sqlx::query_scalar("select id from deliverables")
        .fetch_one(&pool)
        .await
        .unwrap();

    let invalid = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}"),
        &[("title", ""), ("pap_key", "malo")],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(invalid).await;
    assert!(body.contains("id=\"e-title\""));
    assert!(body.contains("id=\"e-pap_key\""));

    let saved = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}"),
        &[
            ("title", "Modulo de pagos v2"),
            ("pap_key", "PAP-9"),
            ("owner_id", &seeded.dev_b.to_string()),
            ("progress", "0"),
            ("color", "green"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let row: (String, Option<String>, Option<String>) =
        sqlx::query_as("select title, pap_key, color from deliverables where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        (
            "Modulo de pagos v2".into(),
            Some("PAP-9".into()),
            Some("green".into())
        )
    );

    let confirm = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(confirm.contains("Cancelar entregable"));
    let cancelled = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(cancelled.status(), StatusCode::OK);
    let status: String = sqlx::query_scalar("select status from deliverables where id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    assert_eq!(count(&pool, "select count(*) from date_changes").await, 2);

    let again = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);

    let with_story = insert_deliverable(&pool, "Con historia", Some("DEV-1")).await;
    let cancelled = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{with_story}/delete"),
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(cancelled.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn date_changes_open_in_a_dialog_and_keep_validating_the_reason(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let id = insert_deliverable(&pool, "Con fechas", None).await;
    sqlx::query("update deliverables set owner_id = $2 where id = $1")
        .bind(id)
        .bind(seeded.dev_a)
        .execute(&pool)
        .await
        .unwrap();
    let first = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/dates"),
        &[("field", "committed"), ("new_date", "2027-03-01")],
        &session.tl,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);

    let dialog = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/dates"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(dialog.contains("Cambiar una fecha"));
    assert!(!dialog.contains("<html"));

    let missing = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/dates"),
        &[
            ("field", "committed"),
            ("new_date", "2027-03-05"),
            ("reason_category", "scope"),
            ("reason_note", ""),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(missing.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(missing).await;
    assert!(body.contains("id=\"e-reason_note\""));
    assert!(body.contains("value=\"2027-03-05\""));

    let proposal = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/date-requests"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(proposal.contains("Proponer un cambio de fecha"));
    let foreign = htmx_get(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &session.dev_b,
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

    let sent = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/date-requests"),
        &[
            ("field", "committed"),
            ("new_date", "2027-03-09"),
            ("reason_category", "scope"),
            ("reason_note", "Cambio de alcance"),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(sent.status(), StatusCode::OK);
    let request: i64 = sqlx::query_scalar("select id from date_change_requests")
        .fetch_one(&pool)
        .await
        .unwrap();

    let approve = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/date-requests/{request}/approve"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(approve.contains("Aprobar cambio de fecha"));
    assert!(approve.contains("Cambio de alcance"));
    let approved = htmx_post(
        session.app.clone(),
        &format!("/date-requests/{request}/approve"),
        &[
            ("reason_category", "scope"),
            ("reason_note", "Cambio de alcance"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(approved.status(), StatusCode::OK);
    let committed: String =
        sqlx::query_scalar("select committed_date::text from deliverables where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(committed, "2027-03-09");

    let status_dialog = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/deliverables/{id}/status"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(status_dialog.contains("Cambiar estado"));
    let changed = htmx_post(
        session.app.clone(),
        &format!("/deliverables/{id}/status"),
        &[("status", "in_review")],
        &session.dev_a,
    )
    .await;
    assert_eq!(changed.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn absences_are_edited_by_their_owner_while_pending_and_by_the_tl_always(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let pending = insert_absence(&pool, seeded.dev_a, "vacation", "2027-03-10", "pending").await;
    let approved = insert_absence(&pool, seeded.dev_a, "vacation", "2027-04-12", "approved").await;
    let vacation = type_id(&pool, "vacation").await.to_string();

    let form = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/absences/{pending}/edit"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(form.contains("Editar ausencia"));
    assert!(form.contains("value=\"2027-03-10\""));
    assert!(!form.contains("name=\"user_id\""));
    let foreign = htmx_get(
        session.app.clone(),
        &format!("/absences/{pending}/edit"),
        &session.dev_b,
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

    let saved = htmx_post(
        session.app.clone(),
        &format!("/absences/{pending}"),
        &[
            ("absence_type_id", &vacation),
            ("start_date", "2027-03-11"),
            ("end_date", "2027-03-12"),
            ("note", "Cambiada"),
            ("color", "coral"),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let row: (String, String, Option<String>) =
        sqlx::query_as("select start_date::text, note, color from absences where id = $1")
            .bind(pending)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        ("2027-03-11".into(), "Cambiada".into(), Some("coral".into()))
    );

    let invalid = htmx_post(
        session.app.clone(),
        &format!("/absences/{pending}"),
        &[
            ("absence_type_id", &vacation),
            ("start_date", "2027-03-12"),
            ("end_date", "2027-03-11"),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_text(invalid)
            .await
            .contains("La fecha final no puede ser anterior a la inicial")
    );

    let locked = htmx_post(
        session.app.clone(),
        &format!("/absences/{approved}"),
        &[
            ("absence_type_id", &vacation),
            ("start_date", "2027-04-13"),
            ("end_date", "2027-04-13"),
        ],
        &session.dev_a,
    )
    .await;
    assert_eq!(locked.status(), StatusCode::FORBIDDEN);

    let by_tl = htmx_post(
        session.app.clone(),
        &format!("/absences/{approved}"),
        &[
            ("user_id", &seeded.dev_b.to_string()),
            ("absence_type_id", &vacation),
            ("start_date", "2027-04-13"),
            ("end_date", "2027-04-13"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(by_tl.status(), StatusCode::OK);
    let (owner, status): (i64, String) =
        sqlx::query_as("select user_id, status from absences where id = $1")
            .bind(approved)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((owner, status.as_str()), (seeded.dev_b, "approved"));

    let manager = htmx_get(
        session.app.clone(),
        &format!("/absences/{pending}/edit"),
        &session.manager,
    )
    .await;
    assert_eq!(manager.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_confirm_dialog_names_what_will_really_happen_to_an_absence(pool: PgPool) {
    let (session, seeded) = setup(&pool).await;
    let pending = insert_absence(&pool, seeded.dev_a, "vacation", "2027-03-10", "pending").await;
    let approved = insert_absence(&pool, seeded.dev_a, "vacation", "2027-04-12", "approved").await;

    let remove = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/absences/{pending}/delete"),
            &session.dev_a,
        )
        .await,
    )
    .await;
    assert!(remove.contains("¿Eliminar esta ausencia?"));
    assert!(remove.contains(">Eliminar</button>"));

    let cancel = body_text(
        htmx_get(
            session.app.clone(),
            &format!("/absences/{approved}/delete"),
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(cancel.contains("¿Cancelar esta ausencia?"));
    assert!(cancel.contains(">Cancelar ausencia</button>"));
    assert!(cancel.contains(">Conservar</a>"));

    let owner_on_approved = htmx_get(
        session.app.clone(),
        &format!("/absences/{approved}/delete"),
        &session.dev_a,
    )
    .await;
    assert_eq!(owner_on_approved.status(), StatusCode::FORBIDDEN);

    let deleted = htmx_post(
        session.app.clone(),
        &format!("/absences/{pending}/delete"),
        &[],
        &session.dev_a,
    )
    .await;
    assert!(
        header(&deleted, "hx-trigger")
            .unwrap()
            .contains("Ausencia eliminada")
    );
    assert_eq!(count(&pool, "select count(*) from absences").await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn holidays_are_edited_and_deleted_from_dialogs(pool: PgPool) {
    let (session, _) = setup(&pool).await;
    let created = htmx_post(
        session.app.clone(),
        "/holidays",
        &[
            ("country_code", "GT"),
            ("day", "2027-09-15"),
            ("name", "Independencia"),
            ("color", ""),
            ("picker", "1"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);

    let invalid = htmx_post(
        session.app.clone(),
        "/holidays",
        &[
            ("country_code", "GT"),
            ("day", "2027-09-16"),
            ("name", ""),
            ("picker", "1"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = body_text(invalid).await;
    assert!(body.contains("id=\"e-name\""));
    assert!(body.contains("name=\"kind\" value=\"holiday\" checked"));

    let edit = body_text(
        htmx_get(
            session.app.clone(),
            "/holidays/GT/2027-09-15/edit",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(edit.contains("Editar festivo"));
    assert!(edit.contains("value=\"Independencia\""));

    let saved = htmx_post(
        session.app.clone(),
        "/holidays/GT/2027-09-15",
        &[
            ("country_code", "GT"),
            ("day", "2027-09-16"),
            ("name", "Independencia patria"),
            ("color", "amber"),
        ],
        &session.tl,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let row: (String, String, Option<String>) =
        sqlx::query_as("select day::text, name, color from holidays")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        (
            "2027-09-16".into(),
            "Independencia patria".into(),
            Some("amber".into())
        )
    );

    let confirm = body_text(
        htmx_get(
            session.app.clone(),
            "/holidays/GT/2027-09-16/delete",
            &session.tl,
        )
        .await,
    )
    .await;
    assert!(confirm.contains("¿Eliminar «Independencia patria»?"));
    let deleted = htmx_post(
        session.app.clone(),
        "/holidays/GT/2027-09-16/delete",
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(count(&pool, "select count(*) from holidays").await, 0);

    let missing = htmx_post(
        session.app.clone(),
        "/holidays/GT/2027-09-16/delete",
        &[],
        &session.tl,
    )
    .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}
