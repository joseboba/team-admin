use axum::extract::Path;
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};

const HTMX: &str = include_str!("../static/htmx-2.0.11.min.js");
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const FONT: &[u8] = include_bytes!("../static/albert-sans-latin-wght.woff2");
const APP_CSS: &str = include_str!("../static/app.css");
const APP_JS: &str = include_str!("../static/app.js");

pub async fn asset(Path(file): Path<String>) -> Response {
    let (content_type, cache, body): (&str, &str, &'static [u8]) = match file.as_str() {
        "htmx-2.0.11.min.js" => ("text/javascript; charset=utf-8", IMMUTABLE, HTMX.as_bytes()),
        "albert-sans-latin-wght.woff2" => ("font/woff2", IMMUTABLE, FONT),
        "app.css" => (
            "text/css; charset=utf-8",
            "public, max-age=300",
            APP_CSS.as_bytes(),
        ),
        "app.js" => (
            "text/javascript; charset=utf-8",
            "public, max-age=300",
            APP_JS.as_bytes(),
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(CONTENT_TYPE, content_type), (CACHE_CONTROL, cache)], body).into_response()
}
