use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::PgPool;
use time::Date;

use crate::auth::{AnyRole, Auth, CurrentUser, TlOnly};
use crate::calendar::{self, Dates};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, Picker, choice};

#[derive(Template)]
#[template(path = "holidays/form.html")]
pub struct HolidayForm {
    action: String,
    cancel_href: String,
    editing: bool,
    picker: Option<Picker>,
    countries: Vec<Choice>,
    fields: HolidayFields,
    errors: Errors,
}

#[derive(Deserialize, Default, Clone)]
pub struct HolidayFields {
    #[serde(default)]
    pub country_code: String,
    #[serde(default)]
    pub day: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub picker: String,
}

#[derive(Deserialize)]
pub struct NewQuery {
    pub date: Option<String>,
}

async fn country_choices(pool: &PgPool, selected: &str) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("select code, name from countries order by name")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(code, name)| {
            let is_selected = code == selected;
            choice(code, name, is_selected)
        })
        .collect())
}

fn back_to(day: &str) -> String {
    match forms::parse_date(day) {
        Ok(date) => format!("/?month={}", calendar::month_key(date)),
        Err(_) => "/".to_string(),
    }
}

async fn render_form(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    status: StatusCode,
    fields: HolidayFields,
    editing: Option<(&str, &str)>,
    errors: Errors,
) -> Result<Response, AppError> {
    let picker =
        (editing.is_none() && fields.picker == "1").then(|| ui::picker("holiday", &fields.day));
    let form = HolidayForm {
        action: editing.map_or_else(
            || "/holidays".to_string(),
            |(country, day)| format!("/holidays/{country}/{day}"),
        ),
        cancel_href: back_to(&fields.day),
        editing: editing.is_some(),
        picker,
        countries: country_choices(&state.pool, &fields.country_code).await?,
        fields,
        errors,
    };
    let title = if form.editing {
        "Editar festivo"
    } else if form.picker.is_some() {
        "Nueva actividad"
    } else {
        "Nuevo festivo"
    };
    ui::dialog(htmx, viewer.nav(), title, status, &form)
}

pub async fn new_form_for(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    date: Option<String>,
    picker: bool,
) -> Result<Response, AppError> {
    let today = calendar::today(&state.pool).await?;
    let country: String = sqlx::query_scalar("select country_code from users where id = $1")
        .bind(viewer.id)
        .fetch_one(&state.pool)
        .await?;
    let day = date
        .filter(|value| forms::parse_date(value).is_ok())
        .unwrap_or_else(|| today.to_string());
    let fields = HolidayFields {
        country_code: country,
        day,
        picker: if picker {
            "1".to_string()
        } else {
            String::new()
        },
        ..HolidayFields::default()
    };
    render_form(
        state,
        viewer,
        htmx,
        StatusCode::OK,
        fields,
        None,
        Errors::default(),
    )
    .await
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Query(query): Query<NewQuery>,
) -> Result<Response, AppError> {
    new_form_for(&state, &user, htmx, query.date, false).await
}

struct Valid {
    country: String,
    day: Date,
    name: String,
    color: Option<String>,
}

fn validate(fields: &HolidayFields, errors: &mut Errors) -> Option<Valid> {
    let country = errors.check("country_code", forms::country_code(&fields.country_code));
    let day = errors.check("day", forms::parse_date(&fields.day));
    let name = errors.check("name", forms::required_text(&fields.name, "El nombre", 120));
    let color = errors.check("color", forms::opt_color(&fields.color));
    Some(Valid {
        country: country?,
        day: day?,
        name: name?,
        color: color?,
    })
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(fields): Form<HolidayFields>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    if let Some(valid) = validate(&fields, &mut errors) {
        let inserted = sqlx::query(
            "insert into holidays (country_code, day, name, color) values ($1, $2, $3, $4)",
        )
        .bind(&valid.country)
        .bind(valid.day)
        .bind(&valid.name)
        .bind(&valid.color)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match inserted {
            Ok(_) => return Ok(ui::saved(htmx, "Festivo marcado", &back_to(&fields.day))),
            Err(AppError::Validation(message)) => errors.set_general(message),
            Err(error) => return Err(error),
        }
    }
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::UNPROCESSABLE_ENTITY,
        fields,
        None,
        errors,
    )
    .await
}

async fn load(pool: &PgPool, country: &str, day: &str) -> Result<(Date, HolidayFields), AppError> {
    let date = forms::parse_date(day)?;
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        "select country_code, name, color from holidays where country_code = $1 and day = $2",
    )
    .bind(country)
    .bind(date)
    .fetch_optional(pool)
    .await?;
    let (country_code, name, color) = row.ok_or(AppError::NotFound)?;
    Ok((
        date,
        HolidayFields {
            country_code,
            day: date.to_string(),
            name,
            color: color.unwrap_or_default(),
            picker: String::new(),
        },
    ))
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((country, day)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let (_, fields) = load(&state.pool, &country, &day).await?;
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::OK,
        fields,
        Some((&country, &day)),
        Errors::default(),
    )
    .await
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((country, day)): Path<(String, String)>,
    Form(fields): Form<HolidayFields>,
) -> Result<Response, AppError> {
    let (original, _) = load(&state.pool, &country, &day).await?;
    let mut errors = Errors::default();
    if let Some(valid) = validate(&fields, &mut errors) {
        let updated = sqlx::query(
            "update holidays set country_code = $3, day = $4, name = $5, color = $6
             where country_code = $1 and day = $2",
        )
        .bind(&country)
        .bind(original)
        .bind(&valid.country)
        .bind(valid.day)
        .bind(&valid.name)
        .bind(&valid.color)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match updated {
            Ok(_) => {
                return Ok(ui::saved(
                    htmx,
                    "Festivo actualizado",
                    &back_to(&fields.day),
                ));
            }
            Err(AppError::Validation(message)) => errors.set_general(message),
            Err(error) => return Err(error),
        }
    }
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::UNPROCESSABLE_ENTITY,
        fields,
        Some((&country, &day)),
        errors,
    )
    .await
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((country, day)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let (date, fields) = load(&state.pool, &country, &day).await?;
    let dates = Dates::load(&state.pool).await?;
    let confirm = ui::confirm_for(
        format!("¿Eliminar «{}»?", fields.name),
        format!(
            "Se quita el festivo del {} ({country}). Los saldos de ausencias vuelven a contar ese día.",
            dates.day(date)
        ),
        format!("/holidays/{country}/{day}/delete"),
        "Eliminar",
        &back_to(&day),
    );
    ui::dialog(
        htmx,
        user.nav(),
        "Eliminar festivo",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((country, day)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let (date, _) = load(&state.pool, &country, &day).await?;
    sqlx::query("delete from holidays where country_code = $1 and day = $2")
        .bind(&country)
        .bind(date)
        .execute(&state.pool)
        .await?;
    Ok(ui::saved(htmx, "Festivo eliminado", &back_to(&day)))
}

pub async fn redirect_calendar(
    State(state): State<AppState>,
    Auth(_, _): Auth<AnyRole>,
    Query(query): Query<crate::home::MonthQuery>,
) -> Result<axum::response::Redirect, AppError> {
    crate::home::redirect_to_month(&state, query.month.as_deref()).await
}
