use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use tower_http::trace::TraceLayer;
use tower_sessions::cookie::SameSite;
use tower_sessions::{Expiry, SessionManagerLayer};

use crate::state::AppState;
use crate::{
    absences, assets, auth, deliverables, health, holidays, home, jira, releases, security, users,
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
        .route("/admin/users/{id}/active", post(users::set_active))
        .route(
            "/admin/users/{id}/reset-password",
            post(users::reset_password),
        )
        .route("/absences", get(absences::mine).post(absences::request))
        .route("/absences/calendar", get(absences::calendar_page))
        .route("/absences/balances", get(absences::team_balances))
        .route("/absences/inbox", get(absences::inbox))
        .route("/absences/{id}/cancel", post(absences::cancel))
        .route("/absences/{id}/approve", post(absences::approve))
        .route("/absences/{id}/reject", post(absences::reject))
        .route(
            "/admin/absence-types",
            get(absences::types_list).post(absences::type_create),
        )
        .route("/admin/absence-types/{id}", post(absences::type_update))
        .route(
            "/admin/quotas",
            get(absences::quotas).post(absences::quota_save),
        )
        .route("/holidays", get(holidays::month_page))
        .route("/admin/holidays", post(holidays::add))
        .route("/admin/holidays/delete", post(holidays::remove))
        .route("/admin/holidays/review", post(holidays::review))
        .route(
            "/admin/countries",
            get(holidays::countries_list).post(holidays::country_create),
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
            post(deliverables::update_status),
        )
        .route("/deliverables/{id}/dates", post(deliverables::change_dates))
        .route(
            "/deliverables/{id}/date-requests",
            post(deliverables::create_request),
        )
        .route("/date-requests", get(deliverables::requests_inbox))
        .route(
            "/date-requests/{id}/approve",
            post(deliverables::approve_request),
        )
        .route(
            "/date-requests/{id}/dismiss",
            post(deliverables::dismiss_request),
        )
        .route("/releases", get(releases::list).post(releases::create))
        .route(
            "/releases/{id}",
            get(releases::detail).post(releases::update),
        )
        .route("/jira", get(jira::index))
        .route("/jira/config", post(jira::save_config))
        .route("/jira/test", post(jira::test_connection))
        .route("/jira/sync", post(jira::start_sync))
        .route("/jira/status", get(jira::status))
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
