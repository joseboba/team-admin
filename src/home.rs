use askama::Template;
use askama_web::WebTemplate;
use axum::extract::State;
use axum::response::{IntoResponse, Response};

use crate::absences::{self, AbsenceLine};
use crate::auth::{AnyRole, Auth, Nav, Role};
use crate::error::AppError;
use crate::holidays;
use crate::state::AppState;

#[derive(Template, WebTemplate)]
#[template(path = "home/tl.html")]
struct TlHome {
    nav: Option<Nav>,
    name: String,
    week: Vec<AbsenceLine>,
    pending: i64,
    unreviewed_month: Option<String>,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/manager.html")]
struct ManagerHome {
    nav: Option<Nav>,
    name: String,
    week: Vec<AbsenceLine>,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/dev.html")]
struct DevHome {
    nav: Option<Nav>,
    name: String,
    week: Vec<AbsenceLine>,
}

pub async fn home(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
) -> Result<Response, AppError> {
    let week = absences::week_absences(&state.pool, &user).await?;
    let nav = user.nav();
    let role = user.role;
    let name = user.name;
    Ok(match role {
        Role::Tl => TlHome {
            nav,
            name,
            week,
            pending: absences::pending_count(&state.pool).await?,
            unreviewed_month: holidays::unreviewed_month(&state.pool).await?,
        }
        .into_response(),
        Role::Manager => ManagerHome { nav, name, week }.into_response(),
        Role::Dev => DevHome { nav, name, week }.into_response(),
    })
}
