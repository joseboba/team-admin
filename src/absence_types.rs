use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::PgPool;

use crate::absences::{measure_label, period_label};
use crate::auth::{Auth, Nav, TlOnly};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, choice};

const LIST: &str = "/admin/absence-types";
const MAX_CODE: usize = 30;

pub struct TypeRow {
    id: i64,
    name: String,
    color: String,
    measure_label: &'static str,
    period_label: &'static str,
    active: bool,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/absence_types.html")]
pub struct TypesPage {
    nav: Option<Nav>,
    rows: Vec<TypeRow>,
}

#[derive(Template)]
#[template(path = "admin/absence_type_form.html")]
pub struct TypeForm {
    editing: bool,
    id: i64,
    name: String,
    measures: Vec<Choice>,
    periods: Vec<Choice>,
    color: String,
    active: bool,
    locked: bool,
    errors: Errors,
}

#[derive(Deserialize, Default)]
pub struct TypeInput {
    #[serde(default)]
    code: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    measure: String,
    #[serde(default)]
    quota_period: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    active: String,
}

struct TypeRecord {
    name: String,
    unit: String,
    measure: String,
    quota_period: String,
    color: String,
    active: bool,
}

fn measure_choices(selected: &str) -> Vec<Choice> {
    ["days", "hours", "both"]
        .into_iter()
        .map(|value| choice(value, measure_label(value), value == selected))
        .collect()
}

fn period_choices(selected: &str) -> Vec<Choice> {
    ["year", "month"]
        .into_iter()
        .map(|value| {
            let label = if value == "year" { "Anual" } else { "Mensual" };
            choice(value, label, value == selected)
        })
        .collect()
}

fn is_on(value: &str) -> bool {
    matches!(value, "on" | "true")
}

fn unit_of(measure: &str) -> &'static str {
    if measure == "hours" { "hour" } else { "day" }
}

fn slug(name: &str) -> String {
    let mut code = String::new();
    for letter in name.chars().flat_map(char::to_lowercase) {
        let mapped = match letter {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        };
        if mapped.is_ascii_lowercase() {
            code.push(mapped);
        } else if !code.is_empty() && !code.ends_with('_') {
            code.push('_');
        }
    }
    let trimmed: String = code.chars().take(MAX_CODE).collect();
    trimmed.trim_end_matches('_').to_string()
}

fn view(editing: bool, id: i64, input: &TypeInput, locked: bool, errors: Errors) -> TypeForm {
    let measure = if input.measure.is_empty() {
        "days"
    } else {
        &input.measure
    };
    let period = if input.quota_period.is_empty() {
        "year"
    } else {
        &input.quota_period
    };
    TypeForm {
        editing,
        id,
        name: input.name.clone(),
        measures: measure_choices(measure),
        periods: period_choices(period),
        color: if input.color.is_empty() {
            "teal".to_string()
        } else {
            input.color.clone()
        },
        active: is_on(&input.active),
        locked,
        errors,
    }
}

async fn load(pool: &PgPool, id: i64) -> Result<TypeRecord, AppError> {
    let row: Option<(String, String, String, String, String, bool)> = sqlx::query_as(
        "select name, unit, measure, quota_period, color, active from absence_types where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let (name, unit, measure, quota_period, color, active) = row.ok_or(AppError::NotFound)?;
    Ok(TypeRecord {
        name,
        unit,
        measure,
        quota_period,
        color,
        active,
    })
}

async fn usage(pool: &PgPool, id: i64) -> Result<(i64, i64), AppError> {
    Ok(sqlx::query_as(
        "select (select count(*) from absences where absence_type_id = $1),
                (select count(*) from absence_quotas where absence_type_id = $1)",
    )
    .bind(id)
    .fetch_one(pool)
    .await?)
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<TypesPage, AppError> {
    let rows: Vec<(i64, String, String, String, String, bool)> = sqlx::query_as(
        "select id, name, color, measure, quota_period, active from absence_types order by id",
    )
    .fetch_all(&state.pool)
    .await?;
    let rows = rows
        .into_iter()
        .map(|(id, name, color, measure, period, active)| TypeRow {
            id,
            name,
            color,
            measure_label: measure_label(&measure),
            period_label: period_label(&period),
            active,
        })
        .collect();
    Ok(TypesPage {
        nav: user.nav(),
        rows,
    })
}

pub async fn new_form(Auth(user, _): Auth<TlOnly>, Htmx(htmx): Htmx) -> Result<Response, AppError> {
    let input = TypeInput::default();
    let form = view(false, 0, &input, false, Errors::default());
    ui::dialog(
        htmx,
        user.nav(),
        "Nuevo tipo de ausencia",
        StatusCode::OK,
        &form,
    )
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(input): Form<TypeInput>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let name = errors.check("name", forms::required_text(&input.name, "El nombre", 60));
    let measure = errors.check(
        "measure",
        known(
            &input.measure,
            &["days", "hours", "both"],
            "La medida no es válida",
        ),
    );
    let period = errors.check(
        "quota_period",
        known(
            &input.quota_period,
            &["month", "year"],
            "El periodo no es válido",
        ),
    );
    let color = errors.check("color", forms::color(&input.color));
    let code = code_for(&input, name.as_deref(), &mut errors);
    if let (Some(name), Some(measure), Some(period), Some(color), Some(code)) =
        (name, measure, period, color, code)
    {
        let inserted = sqlx::query(
            "insert into absence_types (code, name, unit, measure, quota_period, color)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(code)
        .bind(name)
        .bind(unit_of(&measure))
        .bind(&measure)
        .bind(period)
        .bind(color)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match inserted {
            Ok(_) => return Ok(ui::saved(htmx, "Tipo de ausencia creado", LIST)),
            Err(AppError::Validation(message)) => errors.add("name", message),
            Err(error) => return Err(error),
        }
    }
    let form = view(false, 0, &input, false, errors);
    ui::dialog(
        htmx,
        user.nav(),
        "Nuevo tipo de ausencia",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

fn known(value: &str, allowed: &[&str], message: &str) -> Result<String, AppError> {
    if allowed.contains(&value) {
        Ok(value.to_string())
    } else {
        Err(AppError::Validation(message.to_string()))
    }
}

fn code_for(input: &TypeInput, name: Option<&str>, errors: &mut Errors) -> Option<String> {
    if !input.code.trim().is_empty() {
        let code = errors.check(
            "name",
            forms::required_text(&input.code, "El código", MAX_CODE),
        )?;
        if code.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            return Some(code);
        }
        errors.add(
            "name",
            "El código solo admite letras minúsculas y guion bajo".to_string(),
        );
        return None;
    }
    let code = slug(name?);
    if code.is_empty() {
        errors.add("name", "El nombre debe incluir letras".to_string());
        return None;
    }
    Some(code)
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = load(&state.pool, id).await?;
    let (absences, quotas) = usage(&state.pool, id).await?;
    let input = TypeInput {
        name: record.name,
        measure: record.measure,
        quota_period: record.quota_period,
        color: record.color,
        active: if record.active {
            "on".to_string()
        } else {
            String::new()
        },
        ..TypeInput::default()
    };
    let form = view(true, id, &input, absences + quotas > 0, Errors::default());
    ui::dialog(
        htmx,
        user.nav(),
        "Editar tipo de ausencia",
        StatusCode::OK,
        &form,
    )
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(input): Form<TypeInput>,
) -> Result<Response, AppError> {
    let record = load(&state.pool, id).await?;
    let (absences, quotas) = usage(&state.pool, id).await?;
    let locked = absences + quotas > 0;
    let mut errors = Errors::default();
    let name = errors.check("name", forms::required_text(&input.name, "El nombre", 60));
    let measure = if input.measure.is_empty() {
        Some(record.measure.clone())
    } else {
        errors.check(
            "measure",
            known(
                &input.measure,
                &["days", "hours", "both"],
                "La medida no es válida",
            ),
        )
    };
    let period = if input.quota_period.is_empty() {
        Some(record.quota_period.clone())
    } else {
        errors.check(
            "quota_period",
            known(
                &input.quota_period,
                &["month", "year"],
                "El periodo no es válido",
            ),
        )
    };
    let color = if input.color.is_empty() {
        Some(record.color.clone())
    } else {
        errors.check("color", forms::color(&input.color))
    };
    if locked {
        if let Some(measure) = &measure
            && unit_of(measure) != record.unit
        {
            errors.add(
                "measure",
                "No se puede cambiar entre horas y días: el tipo ya tiene ausencias o cupos"
                    .to_string(),
            );
        }
        if let Some(period) = &period
            && *period != record.quota_period
        {
            errors.add(
                "quota_period",
                "No se puede cambiar el periodo: el tipo ya tiene ausencias o cupos".to_string(),
            );
        }
    }
    if errors.is_empty()
        && let (Some(name), Some(measure), Some(period), Some(color)) =
            (name, measure, period, color)
    {
        let active = is_on(&input.active);
        let updated = sqlx::query(
            "update absence_types
             set name = $2, unit = $3, measure = $4, quota_period = $5, color = $6, active = $7
             where id = $1",
        )
        .bind(id)
        .bind(name)
        .bind(unit_of(&measure))
        .bind(&measure)
        .bind(period)
        .bind(color)
        .bind(active)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match updated {
            Ok(_) => return Ok(ui::saved(htmx, "Tipo de ausencia actualizado", LIST)),
            Err(AppError::Validation(message)) => errors.set_general(message),
            Err(error) => return Err(error),
        }
    }
    let form = view(true, id, &input, locked, errors);
    ui::dialog(
        htmx,
        user.nav(),
        "Editar tipo de ausencia",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = load(&state.pool, id).await?;
    let (absences, _) = usage(&state.pool, id).await?;
    let action = format!("{LIST}/{id}/delete");
    let confirm = if absences == 0 {
        ui::confirm_for(
            format!("¿Eliminar {}?", record.name),
            "Se elimina el tipo y los cupos que tenga asignados.".to_string(),
            action,
            "Eliminar",
            LIST,
        )
    } else if record.active {
        ui::confirm_for(
            format!("¿Desactivar {}?", record.name),
            format!(
                "Tiene {absences} ausencias registradas, así que se conserva: deja de ofrecerse para solicitudes nuevas y su historial sigue en el calendario y los saldos."
            ),
            action,
            "Desactivar",
            LIST,
        )
    } else {
        let mut confirm = ui::confirm_for(
            format!("{} ya está inactivo", record.name),
            format!(
                "Tiene {absences} ausencias registradas, por eso no se elimina. Puedes activarlo de nuevo desde Editar."
            ),
            action,
            "",
            LIST,
        );
        confirm.notice_only = true;
        confirm
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Eliminar tipo de ausencia",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    load(&state.pool, id).await?;
    let (absences, _) = usage(&state.pool, id).await?;
    if absences > 0 {
        sqlx::query("update absence_types set active = false where id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
        return Ok(ui::saved(htmx, "Tipo de ausencia desactivado", LIST));
    }
    let mut tx = state.pool.begin().await?;
    sqlx::query("delete from absence_quotas where absence_type_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("delete from absence_types where id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(ui::saved(htmx, "Tipo de ausencia eliminado", LIST))
}
