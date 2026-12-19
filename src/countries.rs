use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::PgPool;

use crate::auth::{Auth, Nav, TlOnly};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Errors, Htmx};

const LIST: &str = "/admin/countries";

pub struct CountryRow {
    code: String,
    name: String,
    users: i64,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/countries.html")]
pub struct CountriesPage {
    nav: Option<Nav>,
    rows: Vec<CountryRow>,
}

#[derive(Template)]
#[template(path = "admin/country_form.html")]
pub struct CountryForm {
    editing: bool,
    code: String,
    name: String,
    errors: Errors,
}

#[derive(Deserialize)]
pub struct CountryInput {
    #[serde(default)]
    code: String,
    #[serde(default)]
    name: String,
}

async fn usage(pool: &PgPool, code: &str) -> Result<(i64, i64), AppError> {
    Ok(sqlx::query_as(
        "select (select count(*) from users where country_code = $1),
                (select count(*) from holidays where country_code = $1)",
    )
    .bind(code)
    .fetch_one(pool)
    .await?)
}

async fn name_of(pool: &PgPool, code: &str) -> Result<String, AppError> {
    sqlx::query_scalar("select name from countries where code = $1")
        .bind(code)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)
}

fn blocked_message(users: i64, holidays: i64) -> String {
    format!(
        "No se puede eliminar: lo usan {users} personas y {holidays} festivos. Cambia a las personas de país y quita sus festivos primero."
    )
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<CountriesPage, AppError> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "select c.code, c.name, count(u.id) filter (where u.active)
         from countries c left join users u on u.country_code = c.code
         group by c.code, c.name order by c.name",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(CountriesPage {
        nav: user.nav(),
        rows: rows
            .into_iter()
            .map(|(code, name, users)| CountryRow { code, name, users })
            .collect(),
    })
}

pub async fn new_form(Auth(user, _): Auth<TlOnly>, Htmx(htmx): Htmx) -> Result<Response, AppError> {
    let form = CountryForm {
        editing: false,
        code: String::new(),
        name: String::new(),
        errors: Errors::default(),
    };
    ui::dialog(htmx, user.nav(), "Nuevo país", StatusCode::OK, &form)
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(input): Form<CountryInput>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let code = errors.check("code", forms::country_code(&input.code));
    let name = errors.check("name", forms::required_text(&input.name, "El nombre", 80));
    if let (Some(code), Some(name)) = (code, name) {
        let inserted = sqlx::query("insert into countries (code, name) values ($1, $2)")
            .bind(code)
            .bind(name)
            .execute(&state.pool)
            .await
            .map_err(AppError::from);
        match inserted {
            Ok(_) => return Ok(ui::saved(htmx, "País creado", LIST)),
            Err(AppError::Validation(message)) => errors.add("code", message),
            Err(error) => return Err(error),
        }
    }
    let form = CountryForm {
        editing: false,
        code: input.code,
        name: input.name,
        errors,
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Nuevo país",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(code): Path<String>,
) -> Result<Response, AppError> {
    let name = name_of(&state.pool, &code).await?;
    let form = CountryForm {
        editing: true,
        code,
        name,
        errors: Errors::default(),
    };
    ui::dialog(htmx, user.nav(), "Editar país", StatusCode::OK, &form)
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(code): Path<String>,
    Form(input): Form<CountryInput>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    if let Some(name) = errors.check("name", forms::required_text(&input.name, "El nombre", 80)) {
        let result = sqlx::query("update countries set name = $2 where code = $1")
            .bind(&code)
            .bind(name)
            .execute(&state.pool)
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        return Ok(ui::saved(htmx, "País actualizado", LIST));
    }
    let form = CountryForm {
        editing: true,
        code,
        name: input.name,
        errors,
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Editar país",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(code): Path<String>,
) -> Result<Response, AppError> {
    let name = name_of(&state.pool, &code).await?;
    let (users, holidays) = usage(&state.pool, &code).await?;
    let mut confirm = ui::confirm_for(
        format!("¿Eliminar {name}?"),
        "El país se elimina por completo.".to_string(),
        format!("/admin/countries/{code}/delete"),
        "Eliminar",
        LIST,
    );
    if users + holidays > 0 {
        confirm.title = format!("{name} no se puede eliminar");
        confirm.message = blocked_message(users, holidays);
        confirm.notice_only = true;
    }
    ui::dialog(htmx, user.nav(), "Eliminar país", StatusCode::OK, &confirm)
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(code): Path<String>,
) -> Result<Response, AppError> {
    name_of(&state.pool, &code).await?;
    let (users, holidays) = usage(&state.pool, &code).await?;
    if users + holidays > 0 {
        return Err(AppError::Conflict(blocked_message(users, holidays)));
    }
    sqlx::query("delete from countries where code = $1")
        .bind(&code)
        .execute(&state.pool)
        .await?;
    Ok(ui::saved(htmx, "País eliminado", LIST))
}
