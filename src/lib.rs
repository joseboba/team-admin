pub mod absence_types;
pub mod absences;
pub mod assets;
pub mod auth;
pub mod calendar;
pub mod charts;
pub mod config;
pub mod countries;
pub mod dashboard;
pub mod deliverables;
pub mod error;
pub mod forms;
pub mod health;
pub mod holidays;
pub mod home;
pub mod metrics;
pub mod quotas;
pub mod releases;
pub mod roadmap;
pub mod routes;
pub mod security;
pub mod state;
pub mod ui;
pub mod users;

use axum::Router;

use crate::state::AppState;

pub fn build_app(state: AppState) -> Router {
    routes::build_router(state)
}
