use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::Date;

use crate::absences::{NO_QUOTA_TYPES, round2, unit_label};
use crate::auth::{Auth, Nav, TlOnly};
use crate::calendar::{self, Dates};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, choice};

const LIST: &str = "/admin/quotas";
const MAX_QUOTA: f64 = 9999.99;

pub struct QuotaRow {
    user_id: i64,
    type_id: i64,
    period_start: Date,
    person: String,
    type_name: String,
    color: String,
    period: String,
    amount: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/quotas.html")]
pub struct QuotasPage {
    nav: Option<Nav>,
    rows: Vec<QuotaRow>,
}

#[derive(Template)]
#[template(path = "admin/quota_form.html")]
pub struct QuotaForm {
    editing: bool,
    action: String,
    person: String,
    type_name: String,
    period: String,
    people: Vec<Choice>,
    types: Vec<Choice>,
    period_start: String,
    amount: String,
    unit_hint: String,
    errors: Errors,
}

#[derive(Deserialize, Default)]
pub struct QuotaInput {
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    absence_type_id: String,
    #[serde(default)]
    period_start: String,
    #[serde(default)]
    amount: String,
}

#[derive(FromRow)]
struct QuotaRecord {
    user_id: i64,
    person: String,
    type_id: i64,
    type_name: String,
    color: String,
    unit: String,
    quota_period: String,
    period_start: Date,
    amount: f64,
}

macro_rules! quota_select {
    () => {
        "select q.user_id, u.name as person, t.id as type_id, t.name as type_name,
        t.color, t.unit, t.quota_period, q.period_start, q.amount::float8 as amount
     from absence_quotas q
     join users u on u.id = q.user_id
     join absence_types t on t.id = q.absence_type_id"
    };
}

fn quantity(unit: &str, value: f64) -> String {
    let value = round2(value);
    let label = match (unit, value == 1.0) {
        ("hour", true) => "hora",
        (_, true) => "día",
        _ => unit_label(unit),
    };
    format!("{} {label}", value.to_string().replace('.', ","))
}

fn period_text(dates: Dates, quota_period: &str, start: Date) -> String {
    if quota_period == "year" {
        start.year().to_string()
    } else {
        dates.day(start)
    }
}

async fn people_choices(pool: &PgPool) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "select id, name from users where active and role in ('tl', 'dev') order by name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| choice(id, name, false))
        .collect())
}

async fn type_choices(pool: &PgPool) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "select id, name, unit, quota_period from absence_types
         where active and code <> all($1::text[]) order by id",
    )
    .bind(NO_QUOTA_TYPES.as_slice())
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, unit, period)| {
            let label = format!(
                "{name} ({}, {})",
                unit_label(&unit),
                crate::absences::period_label(&period)
            );
            choice(id, label, false)
        })
        .collect())
}

async fn one(
    pool: &PgPool,
    user: i64,
    type_id: i64,
    period: &str,
) -> Result<QuotaRecord, AppError> {
    let period = forms::parse_date(period)?;
    let record: Option<QuotaRecord> = sqlx::query_as(concat!(
        quota_select!(),
        " where q.user_id = $1 and q.absence_type_id = $2 and q.period_start = $3"
    ))
    .bind(user)
    .bind(type_id)
    .bind(period)
    .fetch_optional(pool)
    .await?;
    record.ok_or(AppError::NotFound)
}

fn select(mut choices: Vec<Choice>, value: &str) -> Vec<Choice> {
    for option in &mut choices {
        option.selected = option.value == value;
    }
    choices
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<QuotasPage, AppError> {
    let dates = Dates::load(&state.pool).await?;
    let records: Vec<QuotaRecord> = sqlx::query_as(concat!(
        quota_select!(),
        " where u.active and t.code <> all($1::text[]) order by q.period_start desc, u.name, t.id"
    ))
    .bind(NO_QUOTA_TYPES.as_slice())
    .fetch_all(&state.pool)
    .await?;
    Ok(QuotasPage {
        nav: user.nav(),
        rows: records
            .into_iter()
            .map(|record| QuotaRow {
                user_id: record.user_id,
                type_id: record.type_id,
                period_start: record.period_start,
                period: period_text(dates, &record.quota_period, record.period_start),
                amount: quantity(&record.unit, record.amount),
                person: record.person,
                type_name: record.type_name,
                color: record.color,
            })
            .collect(),
    })
}

async fn new_view(
    pool: &PgPool,
    input: &QuotaInput,
    errors: Errors,
) -> Result<QuotaForm, AppError> {
    Ok(QuotaForm {
        editing: false,
        action: LIST.to_string(),
        person: String::new(),
        type_name: String::new(),
        period: String::new(),
        people: select(people_choices(pool).await?, &input.user_id),
        types: select(type_choices(pool).await?, &input.absence_type_id),
        period_start: input.period_start.clone(),
        amount: input.amount.clone(),
        unit_hint: String::new(),
        errors,
    })
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
) -> Result<Response, AppError> {
    let today = calendar::today(&state.pool).await?;
    let first_of_year = today.replace_ordinal(1).unwrap_or(today);
    let input = QuotaInput {
        period_start: first_of_year.to_string(),
        ..QuotaInput::default()
    };
    let form = new_view(&state.pool, &input, Errors::default()).await?;
    ui::dialog(htmx, user.nav(), "Nuevo cupo", StatusCode::OK, &form)
}

async fn persist(
    state: &AppState,
    user_id: i64,
    type_id: i64,
    period_start: &str,
    amount: &str,
    errors: &mut Errors,
) -> Result<bool, AppError> {
    let quota_period: Option<String> = sqlx::query_scalar(
        "select quota_period from absence_types where id = $1 and code <> all($2::text[])",
    )
    .bind(type_id)
    .bind(NO_QUOTA_TYPES.as_slice())
    .fetch_optional(&state.pool)
    .await?;
    let Some(quota_period) = quota_period else {
        errors.add("absence_type_id", "El tipo no es válido".to_string());
        return Ok(false);
    };
    let start = errors.check("period_start", forms::parse_date(period_start));
    let amount = errors.check("amount", forms::parse_amount(amount, "El cupo", MAX_QUOTA));
    let (Some(start), Some(amount)) = (start, amount) else {
        return Ok(false);
    };
    let aligned =
        start.day() == 1 && (quota_period == "month" || start.month() == time::Month::January);
    if !aligned {
        errors.add(
            "period_start",
            "El inicio del periodo no corresponde al tipo de cupo: usa el día 1 (y enero para cupos anuales)".to_string(),
        );
        return Ok(false);
    }
    let saved = sqlx::query(
        "insert into absence_quotas (user_id, absence_type_id, period_start, amount)
         values ($1, $2, $3, $4::text::numeric)
         on conflict (user_id, absence_type_id, period_start) do update set amount = excluded.amount",
    )
    .bind(user_id)
    .bind(type_id)
    .bind(start)
    .bind(format!("{amount:.2}"))
    .execute(&state.pool)
    .await
    .map_err(AppError::from);
    match saved {
        Ok(_) => Ok(true),
        Err(AppError::Validation(message)) => {
            errors.set_general(message);
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(input): Form<QuotaInput>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let user_id = errors
        .check("user_id", forms::opt_id(&input.user_id))
        .flatten();
    let type_id = errors
        .check("absence_type_id", forms::opt_id(&input.absence_type_id))
        .flatten();
    if user_id.is_none() && !errors.has("user_id") {
        errors.add("user_id", "Elige una persona".to_string());
    }
    if type_id.is_none() && !errors.has("absence_type_id") {
        errors.add("absence_type_id", "Elige un tipo".to_string());
    }
    if let (Some(user_id), Some(type_id)) = (user_id, type_id)
        && persist(
            &state,
            user_id,
            type_id,
            &input.period_start,
            &input.amount,
            &mut errors,
        )
        .await?
    {
        return Ok(ui::saved(htmx, "Cupo guardado", LIST));
    }
    let form = new_view(&state.pool, &input, errors).await?;
    ui::dialog(
        htmx,
        user.nav(),
        "Nuevo cupo",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

fn edit_view(record: &QuotaRecord, dates: Dates, amount: String, errors: Errors) -> QuotaForm {
    QuotaForm {
        editing: true,
        action: format!(
            "{LIST}/{}/{}/{}",
            record.user_id, record.type_id, record.period_start
        ),
        person: record.person.clone(),
        type_name: record.type_name.clone(),
        period: period_text(dates, &record.quota_period, record.period_start),
        people: Vec::new(),
        types: Vec::new(),
        period_start: record.period_start.to_string(),
        amount,
        unit_hint: format!("En {}", unit_label(&record.unit)),
        errors,
    }
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((user_id, type_id, period)): Path<(i64, i64, String)>,
) -> Result<Response, AppError> {
    let record = one(&state.pool, user_id, type_id, &period).await?;
    let dates = Dates::load(&state.pool).await?;
    let form = edit_view(
        &record,
        dates,
        round2(record.amount).to_string(),
        Errors::default(),
    );
    ui::dialog(htmx, user.nav(), "Editar cupo", StatusCode::OK, &form)
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((user_id, type_id, period)): Path<(i64, i64, String)>,
    Form(input): Form<QuotaInput>,
) -> Result<Response, AppError> {
    let record = one(&state.pool, user_id, type_id, &period).await?;
    let mut errors = Errors::default();
    if persist(
        &state,
        user_id,
        type_id,
        &period,
        &input.amount,
        &mut errors,
    )
    .await?
    {
        return Ok(ui::saved(htmx, "Cupo actualizado", LIST));
    }
    let dates = Dates::load(&state.pool).await?;
    let form = edit_view(&record, dates, input.amount, errors);
    ui::dialog(
        htmx,
        user.nav(),
        "Editar cupo",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((user_id, type_id, period)): Path<(i64, i64, String)>,
) -> Result<Response, AppError> {
    let record = one(&state.pool, user_id, type_id, &period).await?;
    let dates = Dates::load(&state.pool).await?;
    let confirm = ui::confirm_for(
        "¿Eliminar este cupo?".to_string(),
        format!(
            "Se elimina el cupo de {} para {} ({}). El saldo quedará sin cupo.",
            record.person,
            record.type_name,
            period_text(dates, &record.quota_period, record.period_start)
        ),
        format!("{LIST}/{user_id}/{type_id}/{period}/delete"),
        "Eliminar",
        LIST,
    );
    ui::dialog(htmx, user.nav(), "Eliminar cupo", StatusCode::OK, &confirm)
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path((user_id, type_id, period)): Path<(i64, i64, String)>,
) -> Result<Response, AppError> {
    let record = one(&state.pool, user_id, type_id, &period).await?;
    sqlx::query(
        "delete from absence_quotas where user_id = $1 and absence_type_id = $2 and period_start = $3",
    )
    .bind(user_id)
    .bind(type_id)
    .bind(record.period_start)
    .execute(&state.pool)
    .await?;
    Ok(ui::saved(htmx, "Cupo eliminado", LIST))
}
