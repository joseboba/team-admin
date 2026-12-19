use std::convert::Infallible;

use askama::Template;
use askama_web::WebTemplate;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{Html, IntoResponse, Redirect, Response};

use crate::auth::Nav;
use crate::error::AppError;

pub const COLORS: [&str; 6] = ["teal", "amber", "coral", "green", "violet", "slate"];

pub struct Htmx(pub bool);

impl<S: Send + Sync> FromRequestParts<S> for Htmx {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Htmx(parts.headers.contains_key("hx-request")))
    }
}

pub struct Choice {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

pub fn choice(value: impl ToString, label: impl ToString, selected: bool) -> Choice {
    Choice {
        value: value.to_string(),
        label: label.to_string(),
        selected,
    }
}

#[derive(Default)]
pub struct Errors {
    fields: Vec<(&'static str, String)>,
    general: Option<String>,
}

impl Errors {
    pub fn check<T>(&mut self, field: &'static str, result: Result<T, AppError>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(AppError::Validation(message)) => {
                self.add(field, message);
                None
            }
            Err(_) => {
                self.add(field, "El valor no es válido".to_string());
                None
            }
        }
    }

    pub fn add(&mut self, field: &'static str, message: String) {
        if !self.has(field) {
            self.fields.push((field, message));
        }
    }

    pub fn set_general(&mut self, message: String) {
        self.general = Some(message);
    }

    pub fn has(&self, field: &str) -> bool {
        self.fields.iter().any(|(name, _)| *name == field)
    }

    pub fn on(&self, field: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, message)| message.as_str())
    }

    pub fn general(&self) -> Option<&str> {
        self.general.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.general.is_none()
    }
}

#[derive(Template, WebTemplate)]
#[template(path = "ui/form_page.html")]
struct FormPage {
    nav: Option<Nav>,
    title: String,
    body: String,
}

#[derive(Template)]
#[template(path = "ui/confirm.html")]
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub action: String,
    pub confirm_label: String,
    pub cancel_href: String,
    pub fields: Vec<(String, String)>,
    pub error: Option<String>,
    pub notice_only: bool,
}

#[derive(Template)]
#[template(path = "ui/secret.html")]
pub struct Secret {
    pub title: String,
    pub lead: String,
    pub password: String,
    pub back_href: String,
}

pub fn dialog<T: Template>(
    htmx: bool,
    nav: Option<Nav>,
    title: &str,
    status: StatusCode,
    content: &T,
) -> Result<Response, AppError> {
    let body = content
        .render()
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(if htmx {
        (status, Html(body)).into_response()
    } else {
        let page = FormPage {
            nav,
            title: title.to_string(),
            body,
        };
        (status, page).into_response()
    })
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for unit in text.chars() {
        match unit {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(unit),
            other => {
                let mut buffer = [0u16; 2];
                for code in other.encode_utf16(&mut buffer) {
                    out.push_str(&format!("\\u{code:04x}"));
                }
            }
        }
    }
    out
}

fn saved_event(message: &str, close: bool) -> String {
    format!(
        "{{\"portal:saved\":{{\"message\":\"{}\",\"close\":{close}}}}}",
        escape_json(message)
    )
}

pub fn toast_event(message: &str) -> String {
    format!(
        "{{\"portal:toast\":{{\"message\":\"{}\"}}}}",
        escape_json(message)
    )
}

pub fn saved(htmx: bool, message: &str, fallback: &str) -> Response {
    if !htmx {
        return Redirect::to(fallback).into_response();
    }
    (
        StatusCode::OK,
        [
            ("HX-Trigger", saved_event(message, true)),
            ("HX-Reswap", "none".to_string()),
        ],
    )
        .into_response()
}

pub fn saved_then<T: Template>(
    htmx: bool,
    nav: Option<Nav>,
    title: &str,
    message: &str,
    content: &T,
) -> Result<Response, AppError> {
    let mut response = dialog(htmx, nav, title, StatusCode::OK, content)?;
    if htmx {
        let value = saved_event(message, false)
            .parse()
            .map_err(|_| AppError::Internal("invalid trigger header".to_string()))?;
        response.headers_mut().insert("HX-Trigger", value);
    }
    Ok(response)
}

pub fn confirm_for(
    title: String,
    message: String,
    action: String,
    confirm_label: &str,
    cancel_href: &str,
) -> Confirm {
    Confirm {
        title,
        message,
        action,
        confirm_label: confirm_label.to_string(),
        cancel_href: cancel_href.to_string(),
        fields: Vec::new(),
        error: None,
        notice_only: false,
    }
}

pub struct Kind {
    pub value: &'static str,
    pub label: &'static str,
    pub checked: bool,
}

pub struct Picker {
    pub date: String,
    pub kinds: Vec<Kind>,
}

pub fn picker(selected: &str, date: &str) -> Picker {
    let kinds = [
        ("absence", "Ausencia"),
        ("holiday", "Festivo"),
        ("deliverable", "Entregable"),
    ]
    .into_iter()
    .map(|(value, label)| Kind {
        value,
        label,
        checked: value == selected,
    })
    .collect();
    Picker {
        date: date.to_string(),
        kinds,
    }
}
