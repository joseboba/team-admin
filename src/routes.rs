use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use tower_http::trace::TraceLayer;
use tower_sessions::cookie::SameSite;
use tower_sessions::{Expiry, SessionManagerLayer};

use crate::state::AppState;
use crate::{
    absence_types, absences, assets, auth, countries, dashboard, deliverables, health, holidays,
    home, quotas, releases, roadmap, security, users,
};

pub fn build_router(state: AppState) -> Router {
    let sessions = SessionManagerLayer::new(state.session_store.clone())
        .with_name("portal_sid")
        .with_secure(state.config.cookie_secure)
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_expiry(Expiry::OnInactivity(time::Duration::hours(12)));

    Router::new()
        .route("/health", get(health::health))
        .route("/static/{file}", get(assets::asset))
        .route("/login", get(auth::login_form).post(auth::login_submit))
        .route("/logout", post(auth::logout))
        .route("/", get(home::home))
        .route("/calendar/day", get(home::day_panel))
        .route("/calendar/new", get(home::new_activity))
        .route(
            "/account/password",
            get(auth::password_form).post(auth::password_submit),
        )
        .route("/admin/users", get(users::list).post(users::create))
        .route("/admin/users/new", get(users::new_form))
        .route(
            "/admin/users/{id}",
            get(users::edit_form).post(users::update),
        )
        .route("/admin/users/{id}/role", post(users::change_role))
        .route("/admin/users/{id}/disable", get(users::disable_confirm))
        .route("/admin/users/{id}/active", post(users::set_active))
        .route(
            "/admin/users/{id}/reset-password",
            get(users::reset_confirm).post(users::reset_password),
        )
        .route("/absences", get(absences::mine).post(absences::create))
        .route("/absences/new", get(absences::new_form))
        .route("/absences/balances", get(absences::team_balances))
        .route("/absences/inbox", get(absences::inbox))
        .route("/absences/{id}", post(absences::update))
        .route("/absences/{id}/edit", get(absences::edit_form))
        .route(
            "/absences/{id}/delete",
            get(absences::delete_confirm).post(absences::delete),
        )
        .route("/absences/{id}/approve", post(absences::approve))
        .route("/absences/{id}/reject", post(absences::reject))
        .route("/absences/calendar", get(holidays::redirect_calendar))
        .route(
            "/admin/absence-types",
            get(absence_types::list).post(absence_types::create),
        )
        .route("/admin/absence-types/new", get(absence_types::new_form))
        .route("/admin/absence-types/{id}", post(absence_types::update))
        .route(
            "/admin/absence-types/{id}/edit",
            get(absence_types::edit_form),
        )
        .route(
            "/admin/absence-types/{id}/delete",
            get(absence_types::delete_confirm).post(absence_types::delete),
        )
        .route("/admin/quotas", get(quotas::list).post(quotas::create))
        .route("/admin/quotas/new", get(quotas::new_form))
        .route(
            "/admin/quotas/{user_id}/{type_id}/{period}",
            post(quotas::update),
        )
        .route(
            "/admin/quotas/{user_id}/{type_id}/{period}/edit",
            get(quotas::edit_form),
        )
        .route(
            "/admin/quotas/{user_id}/{type_id}/{period}/delete",
            get(quotas::delete_confirm).post(quotas::delete),
        )
        .route(
            "/holidays",
            get(holidays::redirect_calendar).post(holidays::create),
        )
        .route("/holidays/new", get(holidays::new_form))
        .route("/holidays/{country}/{day}", post(holidays::update))
        .route("/holidays/{country}/{day}/edit", get(holidays::edit_form))
        .route(
            "/holidays/{country}/{day}/delete",
            get(holidays::delete_confirm).post(holidays::delete),
        )
        .route(
            "/admin/countries",
            get(countries::list).post(countries::create),
        )
        .route("/admin/countries/new", get(countries::new_form))
        .route("/admin/countries/{code}", post(countries::update))
        .route("/admin/countries/{code}/edit", get(countries::edit_form))
        .route(
            "/admin/countries/{code}/delete",
            get(countries::delete_confirm).post(countries::delete),
        )
        .route(
            "/deliverables",
            get(deliverables::list).post(deliverables::create),
        )
        .route("/deliverables/new", get(deliverables::new_form))
        .route(
            "/deliverables/{id}",
            get(deliverables::detail).post(deliverables::update),
        )
        .route("/deliverables/{id}/edit", get(deliverables::edit_form))
        .route(
            "/deliverables/{id}/status",
            get(deliverables::status_form).post(deliverables::update_status),
        )
        .route(
            "/deliverables/{id}/progress",
            get(deliverables::progress_form).post(deliverables::update_progress),
        )
        .route(
            "/deliverables/{id}/dates",
            get(deliverables::dates_form).post(deliverables::change_dates),
        )
        .route(
            "/deliverables/{id}/date-requests",
            get(deliverables::dates_form).post(deliverables::create_request),
        )
        .route(
            "/deliverables/{id}/delete",
            get(deliverables::delete_confirm).post(deliverables::delete),
        )
        .route("/date-requests", get(deliverables::requests_inbox))
        .route(
            "/date-requests/{id}/approve",
            get(deliverables::approve_form).post(deliverables::approve_request),
        )
        .route(
            "/date-requests/{id}/dismiss",
            get(deliverables::dismiss_confirm).post(deliverables::dismiss_request),
        )
        .route("/releases", get(releases::list).post(releases::create))
        .route("/releases/new", get(releases::new_form))
        .route(
            "/releases/{id}",
            get(releases::detail).post(releases::update),
        )
        .route("/releases/{id}/edit", get(releases::edit_form))
        .route(
            "/releases/{id}/delete",
            get(releases::delete_confirm).post(releases::delete),
        )
        .route("/dashboard", get(dashboard::index))
        .route("/dashboard/people/{id}", get(dashboard::person))
        .route("/roadmap", get(roadmap::index))
        .route("/roadmap/milestones/new", get(roadmap::new_form))
        .route("/roadmap/milestones", post(roadmap::create))
        .route(
            "/roadmap/milestones/{id}",
            get(roadmap::detail).post(roadmap::update),
        )
        .route("/roadmap/milestones/{id}/edit", get(roadmap::edit_form))
        .route(
            "/roadmap/milestones/{id}/delete",
            get(roadmap::delete_confirm).post(roadmap::delete),
        )
        .layer(from_fn_with_state(
            state.clone(),
            security::same_origin_only,
        ))
        .layer(sessions)
        .layer(security::content_security_policy())
        .layer(security::frame_options())
        .layer(security::referrer_policy())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
