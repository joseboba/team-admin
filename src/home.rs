use askama::Template;
use askama_web::WebTemplate;
use axum::response::{IntoResponse, Response};

use crate::auth::{AnyRole, Auth, Nav, Role};

#[derive(Template, WebTemplate)]
#[template(path = "home/tl.html")]
struct TlHome {
    nav: Option<Nav>,
    name: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/manager.html")]
struct ManagerHome {
    nav: Option<Nav>,
    name: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/dev.html")]
struct DevHome {
    nav: Option<Nav>,
    name: String,
}

pub async fn home(Auth(user, _): Auth<AnyRole>) -> Response {
    let nav = user.nav();
    let name = user.name;
    match user.role {
        Role::Tl => TlHome { nav, name }.into_response(),
        Role::Manager => ManagerHome { nav, name }.into_response(),
        Role::Dev => DevHome { nav, name }.into_response(),
    }
}
