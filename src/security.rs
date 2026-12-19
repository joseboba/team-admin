use axum::extract::{Request, State};
use axum::http::header::ORIGIN;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::state::AppState;

const SEC_FETCH_SITE: &str = "sec-fetch-site";

fn origin_of(url: &str) -> &str {
    let scheme_end = url.find("://").map_or(0, |index| index + 3);
    match url[scheme_end..].find('/') {
        Some(index) => &url[..scheme_end + index],
        None => url,
    }
}

pub async fn same_origin_only(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if safe {
        return next.run(request).await;
    }
    let headers = request.headers();
    let allowed = match headers.get(SEC_FETCH_SITE) {
        Some(site) => site.as_bytes() == b"same-origin",
        None => headers.get(ORIGIN).is_some_and(|origin| {
            origin.as_bytes() == origin_of(&state.config.public_url).as_bytes()
        }),
    };
    if allowed {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "forbidden origin").into_response()
    }
}

fn header_layer(name: &'static str, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(
        HeaderName::from_static(name),
        HeaderValue::from_static(value),
    )
}

pub fn content_security_policy() -> SetResponseHeaderLayer<HeaderValue> {
    header_layer(
        "content-security-policy",
        "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; frame-ancestors 'none'",
    )
}

pub fn frame_options() -> SetResponseHeaderLayer<HeaderValue> {
    header_layer("x-frame-options", "DENY")
}

pub fn referrer_policy() -> SetResponseHeaderLayer<HeaderValue> {
    header_layer("referrer-policy", "same-origin")
}
