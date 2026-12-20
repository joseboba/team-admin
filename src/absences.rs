use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::{Date, Time};

use crate::auth::{Auth, CurrentUser, Nav, Role, TlOnly, TlOrDev, TlOrManager};
use crate::calendar::{self, Dates, Month};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, Picker, choice};

const MAX_HOURS_MINUTES: i64 = 8 * 60;
const MINE: &str = "/absences";
pub const NO_QUOTA_TYPES: [&str; 2] = ["early", "permission"];
const NO_BALANCE_TYPES: [&str; 1] = ["permission"];

pub struct WeekLine {
    pub when: String,
    pub person: String,
    pub type_name: String,
    pub period: String,
    pub note: Option<String>,
}

pub struct BalanceRow {
    pub person: String,
    pub type_name: String,
    pub quota: String,
    pub used: String,
    pub pending: String,
    pub left: String,
}

pub struct EarlyRow {
    pub person: String,
    pub date: String,
    pub duration: &'static str,
    pub label: &'static str,
    pub tone: &'static str,
}

pub struct PermissionRow {
    pub person: String,
    pub month: String,
    pub year: String,
    pub pending: String,
}

pub struct TypeOption {
    id: i64,
    name: String,
    measure: String,
    measure_label: &'static str,
    selected: bool,
}

pub struct MineRow {
    type_name: String,
    color: String,
    period: String,
    status_label: &'static str,
    tone: &'static str,
    note: String,
    id: i64,
    can_edit: bool,
    delete_label: Option<&'static str>,
}

pub struct InboxRow {
    id: i64,
    person: String,
    type_name: String,
    period: String,
    amount: String,
    status_label: &'static str,
    tone: &'static str,
    pending: bool,
    note: Option<String>,
    quota: String,
    used: String,
    left_after: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/mine.html")]
pub struct MinePage {
    nav: Option<Nav>,
    rows: Vec<MineRow>,
    balances: Vec<BalanceRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/balances.html")]
pub struct BalancesPage {
    nav: Option<Nav>,
    year: i32,
    months: Vec<Choice>,
    month_name: String,
    month_lower: String,
    early: Vec<EarlyRow>,
    vacations: Vec<BalanceRow>,
    others: Vec<BalanceRow>,
    permissions: Vec<PermissionRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/inbox.html")]
pub struct InboxPage {
    nav: Option<Nav>,
    rows: Vec<InboxRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/_inbox_row.html")]
pub struct InboxRowFragment {
    row: InboxRow,
}

#[derive(Template)]
#[template(path = "absences/form.html")]
pub struct AbsenceForm {
    title: &'static str,
    action: String,
    cancel_href: String,
    submit_label: &'static str,
    picker: Option<Picker>,
    people: Option<Vec<Choice>>,
    types: Vec<TypeOption>,
    fields: AbsenceFields,
    by_hours: bool,
    errors: Errors,
}

#[derive(Deserialize, Default, Clone)]
pub struct AbsenceFields {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub absence_type_id: String,
    #[serde(default)]
    pub start_date: String,
    #[serde(default)]
    pub end_date: String,
    #[serde(default)]
    pub hours_mode: String,
    #[serde(default)]
    pub duration: String,
    #[serde(default)]
    pub start_time: String,
    #[serde(default)]
    pub end_time: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub picker: String,
}

#[derive(Deserialize)]
pub struct NewQuery {
    pub date: Option<String>,
}

#[derive(Deserialize)]
pub struct PeriodQuery {
    year: Option<i32>,
    month: Option<u8>,
}

#[derive(FromRow)]
struct BalanceRecord {
    code: String,
    person: String,
    type_name: String,
    unit: String,
    quota: Option<f64>,
    used: f64,
    pending: f64,
}

#[derive(FromRow)]
struct EarlyRecord {
    name: String,
    start_date: Option<Date>,
    half_day: Option<bool>,
    status: Option<String>,
}

#[derive(FromRow)]
struct MineRecord {
    id: i64,
    type_name: String,
    color: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    half_day: bool,
    start_time: Option<Time>,
    end_time: Option<Time>,
    status: String,
    note: Option<String>,
}

#[derive(FromRow)]
struct InboxRecord {
    id: i64,
    person: String,
    type_name: String,
    unit: String,
    type_unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    half_day: bool,
    start_time: Option<Time>,
    end_time: Option<Time>,
    status: String,
    amount: f64,
    note: Option<String>,
    quota: Option<f64>,
    used: f64,
}

#[derive(FromRow)]
struct WeekRecord {
    person: String,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    half_day: bool,
    start_time: Option<Time>,
    end_time: Option<Time>,
    note: Option<String>,
}

#[derive(FromRow)]
struct EditRecord {
    user_id: i64,
    absence_type_id: i64,
    unit: String,
    half_day: bool,
    start_date: Date,
    end_date: Date,
    start_time: Option<Time>,
    end_time: Option<Time>,
    status: String,
    note: Option<String>,
    color: Option<String>,
}

struct Valid {
    user_id: i64,
    type_id: i64,
    unit: &'static str,
    start: Date,
    end: Date,
    hours: Option<String>,
    half_day: bool,
    times: Option<(Time, Time)>,
    note: Option<String>,
    color: Option<String>,
}

pub fn unit_label(unit: &str) -> &'static str {
    if unit == "hour" { "horas" } else { "días" }
}

pub fn measure_label(measure: &str) -> &'static str {
    match measure {
        "hours" => "Horas",
        "both" => "Días u horas",
        _ => "Días",
    }
}

pub fn period_label(period: &str) -> &'static str {
    if period == "month" {
        "mensual"
    } else {
        "anual"
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "pending" => "Pendiente",
        "approved" => "Aprobada",
        "rejected" => "Rechazada",
        _ => "Cancelada",
    }
}

pub fn status_tone(status: &str) -> &'static str {
    match status {
        "pending" => "is-amber",
        "approved" => "is-green",
        "rejected" => "is-red",
        _ => "is-neutral",
    }
}

pub fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn quantity(unit: &str, value: f64) -> String {
    let value = round2(value).to_string().replace('.', ",");
    if unit == "hour" {
        format!("{value} h")
    } else {
        format!("{value} d")
    }
}

pub fn clock(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

pub fn period_text(
    dates: Dates,
    unit: &str,
    start: Date,
    end: Date,
    hours: Option<f64>,
    half_day: bool,
    times: Option<(Time, Time)>,
) -> String {
    if half_day {
        return format!("{} · medio día", dates.day(start));
    }
    match (unit, hours, times) {
        ("hour", Some(hours), Some((from, to))) => format!(
            "{} · {} a {} ({})",
            dates.day(start),
            clock(from),
            clock(to),
            quantity(unit, hours)
        ),
        ("hour", Some(hours), None) => format!("{} · {}", dates.day(start), quantity(unit, hours)),
        _ => dates.range(start, end),
    }
}

fn times_of(start: Option<Time>, end: Option<Time>) -> Option<(Time, Time)> {
    start.zip(end)
}

fn balance_rows(records: Vec<BalanceRecord>) -> Vec<BalanceRow> {
    records
        .into_iter()
        .map(|record| BalanceRow {
            quota: record.quota.map_or("Sin cupo".to_string(), |quota| {
                quantity(&record.unit, quota)
            }),
            left: record.quota.map_or("–".to_string(), |quota| {
                quantity(&record.unit, quota - record.used)
            }),
            used: quantity(&record.unit, record.used),
            pending: quantity(&record.unit, record.pending),
            person: record.person,
            type_name: record.type_name,
        })
        .collect()
}

async fn balance_records(
    pool: &PgPool,
    reference: Date,
    user: Option<i64>,
    excluded: &[&str],
) -> Result<Vec<BalanceRecord>, AppError> {
    Ok(sqlx::query_as(
        "select u.name as person, t.code, t.name as type_name, t.unit,
            (case when t.code = 'early' then 1 else q.amount end)::float8 as quota,
            absence_usage(u.id, t.id, 'approved', p.period_start, p.period_end)::float8 as used,
            absence_usage(u.id, t.id, 'pending', p.period_start, p.period_end)::float8 as pending
         from users u
         cross join absence_types t
         cross join lateral (
            select ps::date as period_start,
                (ps + case t.quota_period when 'month' then interval '1 month' else interval '1 year' end
                    - interval '1 day')::date as period_end
            from (select date_trunc(t.quota_period, $2::date) as ps) x
         ) p
         cross join lateral (
            select sum(amount) as amount
            from absence_quotas
            where user_id = u.id and absence_type_id = t.id
              and period_start between p.period_start and p.period_end
         ) q
         where u.active and u.role in ('tl', 'dev') and t.active
           and t.code <> all($3::text[])
           and ($1::bigint is null or u.id = $1)
         order by u.name, t.id",
    )
    .bind(user)
    .bind(reference)
    .bind(excluded)
    .fetch_all(pool)
    .await?)
}

pub async fn balances(
    pool: &PgPool,
    reference: Date,
    user: Option<i64>,
) -> Result<Vec<BalanceRow>, AppError> {
    Ok(balance_rows(
        balance_records(pool, reference, user, &NO_BALANCE_TYPES).await?,
    ))
}

async fn early_rows(pool: &PgPool, month: &Month) -> Result<Vec<EarlyRow>, AppError> {
    let records: Vec<EarlyRecord> = sqlx::query_as(
        "select u.name, e.start_date, e.half_day, e.status
         from users u
         left join lateral (
            select a.start_date, a.half_day, a.status
            from absences a
            join absence_types t on t.id = a.absence_type_id
            where a.user_id = u.id and t.code = 'early'
              and a.status in ('pending', 'approved')
              and a.start_date between $1 and $2
            order by a.status = 'approved' desc, a.start_date
            limit 1
         ) e on true
         where u.active and u.role in ('tl', 'dev')
         order by u.name",
    )
    .bind(month.first)
    .bind(month.last)
    .fetch_all(pool)
    .await?;
    let dates = Dates::new(month.first);
    Ok(records
        .into_iter()
        .map(|record| {
            let (person, date, half_day) = (record.name, record.start_date, record.half_day);
            let (label, tone) = match record.status.as_deref() {
                Some("approved") => ("Aprobado", "is-green"),
                Some(_) => ("Pendiente", "is-amber"),
                None => ("Disponible", "is-teal"),
            };
            EarlyRow {
                person,
                date: date.map_or("–".to_string(), |date| dates.day(date)),
                duration: match (date, half_day) {
                    (None, _) => "–",
                    (_, Some(true)) => "Medio día",
                    _ => "Día completo",
                },
                label,
                tone,
            }
        })
        .collect())
}

async fn permission_rows(pool: &PgPool, month: &Month) -> Result<Vec<PermissionRow>, AppError> {
    let year_first = month.first.replace_ordinal(1).unwrap_or(month.first);
    let year_last = year_first
        .replace_ordinal(time::util::days_in_year(year_first.year()))
        .unwrap_or(month.last);
    let records: Vec<(String, f64, f64, f64)> = sqlx::query_as(
        "select u.name,
            absence_usage(u.id, t.id, 'approved', $1, $2)::float8,
            absence_usage(u.id, t.id, 'approved', $3, $4)::float8,
            absence_usage(u.id, t.id, 'pending', $1, $2)::float8
         from users u
         cross join absence_types t
         where u.active and u.role in ('tl', 'dev') and t.code = 'permission'
         order by u.name",
    )
    .bind(month.first)
    .bind(month.last)
    .bind(year_first)
    .bind(year_last)
    .fetch_all(pool)
    .await?;
    Ok(records
        .into_iter()
        .map(|(person, month_used, year_used, pending)| PermissionRow {
            person,
            month: quantity("day", month_used),
            year: quantity("day", year_used),
            pending: quantity("day", pending),
        })
        .collect())
}

async fn type_options(
    pool: &PgPool,
    selected: Option<i64>,
    keep: Option<i64>,
) -> Result<Vec<TypeOption>, AppError> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "select id, name, measure from absence_types where active or id = $1 order by id",
    )
    .bind(keep)
    .fetch_all(pool)
    .await?;
    let first = rows.first().map(|(id, _, _)| *id);
    let selected = selected.or(first);
    Ok(rows
        .into_iter()
        .map(|(id, name, measure)| TypeOption {
            id,
            name,
            measure_label: measure_label(&measure),
            measure,
            selected: Some(id) == selected,
        })
        .collect())
}

async fn people_choices(pool: &PgPool, selected: i64) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "select id, name from users where active and role in ('tl', 'dev') order by name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| choice(id, name, id == selected))
        .collect())
}

fn can_edit(viewer: &CurrentUser, owner: i64, status: &str) -> bool {
    match viewer.role {
        Role::Tl => matches!(status, "pending" | "approved"),
        Role::Dev => owner == viewer.id && status == "pending",
        Role::Manager => false,
    }
}

fn delete_label(viewer: &CurrentUser, owner: i64, status: &str) -> Option<&'static str> {
    match (viewer.role, status) {
        (Role::Tl, "pending") => Some("Eliminar"),
        (Role::Tl, "approved") => Some("Cancelar ausencia"),
        (Role::Dev, "pending") if owner == viewer.id => Some("Eliminar"),
        _ => None,
    }
}

pub fn can_edit_absence(viewer: &CurrentUser, owner: i64, status: &str) -> bool {
    can_edit(viewer, owner, status)
}

pub fn delete_label_for(viewer: &CurrentUser, owner: i64, status: &str) -> Option<&'static str> {
    delete_label(viewer, owner, status)
}

async fn render_form(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    status: StatusCode,
    mut fields: AbsenceFields,
    errors: Errors,
    editing: Option<(i64, i64)>,
) -> Result<Response, AppError> {
    let selected_type = forms::opt_id(&fields.absence_type_id).ok().flatten();
    let types = type_options(&state.pool, selected_type, editing.map(|(_, t)| t)).await?;
    let current_type = types
        .iter()
        .find(|option| option.selected)
        .map(|option| (option.id, option.measure.clone()));
    if let Some((id, measure)) = &current_type {
        fields.absence_type_id = id.to_string();
        if measure == "hours" {
            fields.hours_mode = "on".to_string();
        }
    }
    let people = if viewer.role == Role::Tl {
        let selected = forms::opt_id(&fields.user_id)
            .ok()
            .flatten()
            .unwrap_or(viewer.id);
        Some(people_choices(&state.pool, selected).await?)
    } else {
        None
    };
    let picker = (viewer.role == Role::Tl && editing.is_none() && fields.picker == "1")
        .then(|| ui::picker("absence", &fields.start_date));
    let is_editing = editing.is_some();
    let form = AbsenceForm {
        title: if is_editing {
            "Editar ausencia"
        } else if picker.is_some() {
            "Nueva actividad"
        } else {
            "Nueva ausencia"
        },
        action: editing.map_or_else(|| MINE.to_string(), |(id, _)| format!("{MINE}/{id}")),
        cancel_href: if fields.picker == "1" {
            "/".to_string()
        } else {
            MINE.to_string()
        },
        submit_label: if is_editing { "Guardar" } else { "Solicitar" },
        picker,
        people,
        types,
        by_hours: fields.hours_mode == "on",
        fields,
        errors,
    };
    ui::dialog(htmx, viewer.nav(), form.title, status, &form)
}

pub fn blank_fields(
    date: Option<String>,
    today: Date,
    viewer: &CurrentUser,
    picker: bool,
) -> AbsenceFields {
    let date = date
        .filter(|value| forms::parse_date(value).is_ok())
        .unwrap_or_else(|| today.to_string());
    AbsenceFields {
        user_id: viewer.id.to_string(),
        start_date: date.clone(),
        end_date: date,
        start_time: "09:00".to_string(),
        end_time: "10:00".to_string(),
        picker: if picker {
            "1".to_string()
        } else {
            String::new()
        },
        ..AbsenceFields::default()
    }
}

pub async fn new_form_for(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    date: Option<String>,
    picker: bool,
) -> Result<Response, AppError> {
    let today = calendar::today(&state.pool).await?;
    let fields = blank_fields(date, today, viewer, picker);
    render_form(
        state,
        viewer,
        htmx,
        StatusCode::OK,
        fields,
        Errors::default(),
        None,
    )
    .await
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Query(query): Query<NewQuery>,
) -> Result<Response, AppError> {
    new_form_for(&state, &user, htmx, query.date, false).await
}

async fn validate(
    pool: &PgPool,
    viewer: &CurrentUser,
    fields: &AbsenceFields,
    keep_type: Option<i64>,
    editing: Option<i64>,
    errors: &mut Errors,
) -> Result<Option<Valid>, AppError> {
    let user_id = if viewer.role == Role::Tl {
        match errors.check("user_id", forms::opt_id(&fields.user_id)) {
            Some(Some(id)) => {
                let exists: bool = sqlx::query_scalar(
                    "select exists (select 1 from users where id = $1 and active and role in ('tl', 'dev'))",
                )
                .bind(id)
                .fetch_one(pool)
                .await?;
                if exists {
                    Some(id)
                } else {
                    errors.add("user_id", "La persona no es válida".to_string());
                    None
                }
            }
            Some(None) => Some(viewer.id),
            None => None,
        }
    } else {
        Some(viewer.id)
    };

    let type_id = errors
        .check("absence_type_id", forms::opt_id(&fields.absence_type_id))
        .flatten();
    let found: Option<(String, String)> = match type_id {
        Some(id) => {
            sqlx::query_as(
                "select measure, code from absence_types where id = $1 and (active or id = $2)",
            )
            .bind(id)
            .bind(keep_type)
            .fetch_optional(pool)
            .await?
        }
        None => None,
    };
    let is_early = found.as_ref().is_some_and(|(_, code)| code == "early");
    let measure = found.map(|(measure, _)| measure);
    if measure.is_none() && !errors.has("absence_type_id") {
        errors.add("absence_type_id", "El tipo no es válido".to_string());
    }

    let start = errors.check("start_date", forms::parse_date(&fields.start_date));
    let end = if fields.end_date.trim().is_empty() {
        start
    } else {
        errors.check("end_date", forms::parse_date(&fields.end_date))
    };
    let requested_hours = fields.hours_mode == "on";
    let by_hours = match measure.as_deref() {
        Some("hours") => true,
        Some("days") => {
            if requested_hours {
                errors.add("hours_mode", "Este tipo solo se mide en días".to_string());
            }
            false
        }
        _ => requested_hours,
    };

    let half_day = !by_hours && fields.duration == "half";
    let mut hours = None;
    let mut times = None;
    let mut end = end;
    if by_hours {
        end = start;
        let from = errors.check("start_time", forms::parse_time(&fields.start_time));
        let to = errors.check("end_time", forms::parse_time(&fields.end_time));
        if let (Some(from), Some(to)) = (from, to) {
            let minutes = (to - from).whole_minutes();
            if minutes <= 0 {
                errors.add(
                    "end_time",
                    "La hora final debe ser posterior a la inicial".to_string(),
                );
            } else if minutes > MAX_HOURS_MINUTES {
                errors.add(
                    "end_time",
                    "Una ausencia por horas no puede superar la jornada de 8 horas".to_string(),
                );
            } else {
                hours = Some(format!("{:.2}", minutes as f64 / 60.0));
                times = Some((from, to));
            }
        }
    } else if let (Some(start), Some(end)) = (start, end) {
        if end < start {
            errors.add(
                "end_date",
                "La fecha final no puede ser anterior a la inicial".to_string(),
            );
        } else if half_day && end != start {
            errors.add(
                "end_date",
                "El medio día se registra en un solo día".to_string(),
            );
        } else if is_early && end != start {
            errors.add(
                "end_date",
                "El early se registra en un solo día".to_string(),
            );
        }
    }
    if is_early
        && let (Some(user_id), Some(start)) = (user_id, start)
        && !errors.has("start_date")
        && early_taken(pool, user_id, start, editing).await?
    {
        errors.add("start_date", "Ya hay un early en ese mes".to_string());
    }

    let note = forms::opt_text(&fields.note);
    if note.as_ref().is_some_and(|text| text.chars().count() > 500) {
        errors.add("note", "La nota admite hasta 500 caracteres".to_string());
    }
    let color = errors.check("color", forms::opt_color(&fields.color));

    if !errors.is_empty() {
        return Ok(None);
    }
    let (Some(user_id), Some(type_id), Some(start), Some(end), Some(color)) =
        (user_id, type_id, start, end, color)
    else {
        return Ok(None);
    };
    Ok(Some(Valid {
        user_id,
        type_id,
        unit: if by_hours { "hour" } else { "day" },
        start,
        end,
        hours,
        half_day,
        times,
        note,
        color,
    }))
}

async fn early_taken(
    pool: &PgPool,
    user_id: i64,
    date: Date,
    editing: Option<i64>,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar(
        "select exists (
            select 1 from absences a
            join absence_types t on t.id = a.absence_type_id
            where t.code = 'early' and a.user_id = $1
              and a.status in ('pending', 'approved')
              and date_trunc('month', a.start_date) = date_trunc('month', $2::date)
              and a.id is distinct from $3
        )",
    )
    .bind(user_id)
    .bind(date)
    .bind(editing)
    .fetch_one(pool)
    .await?)
}

fn after_save(fields: &AbsenceFields) -> String {
    match forms::parse_date(&fields.start_date) {
        Ok(date) if fields.picker == "1" => format!("/?month={}", calendar::month_key(date)),
        _ => MINE.to_string(),
    }
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Form(fields): Form<AbsenceFields>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    if let Some(valid) = validate(&state.pool, &user, &fields, None, None, &mut errors).await? {
        let inserted = sqlx::query(
            "insert into absences
                (user_id, absence_type_id, unit, start_date, end_date, hours, half_day, start_time, end_time, note, color)
             values ($1, $2, $3, $4, $5, $6::text::numeric, $7, $8, $9, $10, $11)",
        )
        .bind(valid.user_id)
        .bind(valid.type_id)
        .bind(valid.unit)
        .bind(valid.start)
        .bind(valid.end)
        .bind(&valid.hours)
        .bind(valid.half_day)
        .bind(valid.times.map(|(from, _)| from))
        .bind(valid.times.map(|(_, to)| to))
        .bind(&valid.note)
        .bind(&valid.color)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match inserted {
            Ok(_) => return Ok(ui::saved(htmx, "Ausencia registrada", &after_save(&fields))),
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
        errors,
        None,
    )
    .await
}

async fn load_editable(
    pool: &PgPool,
    viewer: &CurrentUser,
    id: i64,
) -> Result<EditRecord, AppError> {
    let record: Option<EditRecord> = sqlx::query_as(
        "select user_id, absence_type_id, unit, half_day, start_date, end_date, start_time, end_time,
            status, note, color
         from absences where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let record = record.ok_or(AppError::NotFound)?;
    if viewer.role != Role::Tl && record.user_id != viewer.id {
        return Err(AppError::NotFound);
    }
    if !matches!(record.status.as_str(), "pending" | "approved") {
        return Err(AppError::Conflict(
            "Solo se editan ausencias pendientes o aprobadas".to_string(),
        ));
    }
    if !can_edit(viewer, record.user_id, &record.status) {
        return Err(AppError::Forbidden);
    }
    Ok(record)
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = load_editable(&state.pool, &user, id).await?;
    let by_hours = record.unit == "hour";
    let fields = AbsenceFields {
        user_id: record.user_id.to_string(),
        absence_type_id: record.absence_type_id.to_string(),
        start_date: record.start_date.to_string(),
        end_date: record.end_date.to_string(),
        hours_mode: if by_hours {
            "on".to_string()
        } else {
            String::new()
        },
        duration: if record.half_day {
            "half".to_string()
        } else {
            String::new()
        },
        start_time: record.start_time.map_or("09:00".to_string(), clock),
        end_time: record.end_time.map_or("10:00".to_string(), clock),
        note: record.note.unwrap_or_default(),
        color: record.color.unwrap_or_default(),
        picker: String::new(),
    };
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::OK,
        fields,
        Errors::default(),
        Some((id, record.absence_type_id)),
    )
    .await
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(fields): Form<AbsenceFields>,
) -> Result<Response, AppError> {
    let record = load_editable(&state.pool, &user, id).await?;
    let mut errors = Errors::default();
    if let Some(valid) = validate(
        &state.pool,
        &user,
        &fields,
        Some(record.absence_type_id),
        Some(id),
        &mut errors,
    )
    .await?
    {
        let owner = if user.role == Role::Tl {
            valid.user_id
        } else {
            record.user_id
        };
        let updated = sqlx::query(
            "update absences
             set user_id = $2, absence_type_id = $3, unit = $4, start_date = $5, end_date = $6,
                 hours = $7::text::numeric, half_day = $8, start_time = $9, end_time = $10,
                 note = $11, color = $12
             where id = $1",
        )
        .bind(id)
        .bind(owner)
        .bind(valid.type_id)
        .bind(valid.unit)
        .bind(valid.start)
        .bind(valid.end)
        .bind(&valid.hours)
        .bind(valid.half_day)
        .bind(valid.times.map(|(from, _)| from))
        .bind(valid.times.map(|(_, to)| to))
        .bind(&valid.note)
        .bind(&valid.color)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match updated {
            Ok(_) => return Ok(ui::saved(htmx, "Ausencia actualizada", MINE)),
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
        errors,
        Some((id, record.absence_type_id)),
    )
    .await
}

async fn load_deletable(
    pool: &PgPool,
    viewer: &CurrentUser,
    id: i64,
) -> Result<(String, &'static str, Dates, Date, Date), AppError> {
    let row: Option<(i64, String, String, Date, Date)> = sqlx::query_as(
        "select a.user_id, a.status, u.name, a.start_date, a.end_date
         from absences a join users u on u.id = a.user_id where a.id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let (owner, status, person, start, end) = row.ok_or(AppError::NotFound)?;
    if viewer.role != Role::Tl && owner != viewer.id {
        return Err(AppError::NotFound);
    }
    let label = match delete_label(viewer, owner, &status) {
        Some(label) => label,
        None if matches!(status.as_str(), "pending" | "approved") => {
            return Err(AppError::Forbidden);
        }
        None => {
            return Err(AppError::Conflict(
                "Esta ausencia ya no se puede cambiar".to_string(),
            ));
        }
    };
    Ok((person, label, Dates::load(pool).await?, start, end))
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let (person, label, dates, start, end) = load_deletable(&state.pool, &user, id).await?;
    let when = dates.range(start, end);
    let (title, message) = if label == "Eliminar" {
        (
            "¿Eliminar esta ausencia?".to_string(),
            format!("Se elimina la solicitud de {person} del {when}."),
        )
    } else {
        (
            "¿Cancelar esta ausencia?".to_string(),
            format!(
                "La ausencia de {person} del {when} queda como cancelada y deja de contar en el saldo."
            ),
        )
    };
    let confirm = ui::confirm_for(title, message, format!("{MINE}/{id}/delete"), label, MINE);
    ui::dialog(htmx, user.nav(), label, StatusCode::OK, &confirm)
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let (_, label, _, _, _) = load_deletable(&state.pool, &user, id).await?;
    if label == "Eliminar" {
        sqlx::query("delete from absences where id = $1 and status = 'pending'")
            .bind(id)
            .execute(&state.pool)
            .await?;
        Ok(ui::saved(htmx, "Ausencia eliminada", MINE))
    } else {
        sqlx::query(
            "update absences set status = 'cancelled' where id = $1 and status = 'approved'",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
        Ok(ui::saved(htmx, "Ausencia cancelada", MINE))
    }
}

pub async fn mine(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
) -> Result<MinePage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let dates = Dates::new(today);
    let records: Vec<MineRecord> = sqlx::query_as(
        "select a.id, t.name as type_name, coalesce(a.color, t.color) as color, a.unit,
            a.start_date, a.end_date, a.hours::float8 as hours, a.half_day, a.start_time, a.end_time,
            a.status, a.note
         from absences a join absence_types t on t.id = a.absence_type_id
         where a.user_id = $1
         order by a.start_date desc, a.id desc",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let rows = records
        .into_iter()
        .map(|record| MineRow {
            id: record.id,
            period: period_text(
                dates,
                &record.unit,
                record.start_date,
                record.end_date,
                record.hours,
                record.half_day,
                times_of(record.start_time, record.end_time),
            ),
            status_label: status_label(&record.status),
            tone: status_tone(&record.status),
            can_edit: can_edit(&user, user.id, &record.status),
            delete_label: delete_label(&user, user.id, &record.status),
            note: record.note.unwrap_or_default(),
            color: record.color,
            type_name: record.type_name,
        })
        .collect();
    Ok(MinePage {
        nav: user.nav(),
        rows,
        balances: balances(&state.pool, today, Some(user.id)).await?,
    })
}

pub async fn week_absences(pool: &PgPool, viewer: &CurrentUser) -> Result<Vec<WeekLine>, AppError> {
    let records: Vec<WeekRecord> = sqlx::query_as(
        "select u.name as person, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.half_day, a.start_time, a.end_time,
            case when $1 = 'tl' or a.user_id = $2 then a.note end as note
         from absences a
         join users u on u.id = a.user_id
         join absence_types t on t.id = a.absence_type_id
         where a.status = 'approved' and ($1 <> 'dev' or a.user_id = $2)
           and a.start_date <= date_trunc('week', current_date)::date + 6
           and a.end_date >= date_trunc('week', current_date)::date
         order by a.start_date, u.name",
    )
    .bind(viewer.role.as_str())
    .bind(viewer.id)
    .fetch_all(pool)
    .await?;
    let dates = Dates::load(pool).await?;
    Ok(records
        .into_iter()
        .map(|record| WeekLine {
            when: dates.day(record.start_date),
            period: period_text(
                dates,
                &record.unit,
                record.start_date,
                record.end_date,
                record.hours,
                record.half_day,
                times_of(record.start_time, record.end_time),
            ),
            person: record.person,
            type_name: record.type_name,
            note: record.note,
        })
        .collect())
}

pub async fn team_balances(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrManager>,
    Query(query): Query<PeriodQuery>,
) -> Result<BalancesPage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let year = query.year.unwrap_or_else(|| today.year());
    let number = query.month.unwrap_or_else(|| u8::from(today.month()));
    let calendar_month = time::Month::try_from(number)
        .map_err(|_| AppError::Validation("El mes no es válido".to_string()))?;
    let first = Date::from_calendar_date(year, calendar_month, 1)
        .map_err(|_| AppError::Validation("El año no es válido".to_string()))?;
    let month = Month::of(first)?;
    let months = (1..=12u8)
        .filter_map(|number| time::Month::try_from(number).ok())
        .filter_map(|each| Date::from_calendar_date(year, each, 1).ok())
        .map(|date| {
            let name = calendar::month_name(date);
            let label: String = name
                .chars()
                .take(1)
                .flat_map(char::to_uppercase)
                .chain(name.chars().skip(1))
                .collect();
            choice(
                u8::from(date.month()),
                label,
                date.month() == calendar_month,
            )
        })
        .collect::<Vec<_>>();
    let month_name = months
        .iter()
        .find(|option| option.selected)
        .map(|option| option.label.clone())
        .unwrap_or_default();
    let (vacation, others): (Vec<_>, Vec<_>) =
        balance_records(&state.pool, month.first, None, &NO_QUOTA_TYPES)
            .await?
            .into_iter()
            .partition(|record| record.code == "vacation");
    Ok(BalancesPage {
        nav: user.nav(),
        year,
        month_lower: month_name.to_lowercase(),
        month_name,
        months,
        early: early_rows(&state.pool, &month).await?,
        vacations: balance_rows(vacation),
        others: balance_rows(others),
        permissions: permission_rows(&state.pool, &month).await?,
    })
}

async fn inbox_rows(
    pool: &PgPool,
    viewer: &CurrentUser,
    id: Option<i64>,
) -> Result<Vec<InboxRow>, AppError> {
    let records: Vec<InboxRecord> = sqlx::query_as(
        "select a.id, u.name as person, t.name as type_name, a.unit, t.unit as type_unit,
            a.start_date, a.end_date, a.hours::float8 as hours, a.half_day, a.start_time, a.end_time, a.status,
            (case when a.unit = 'day'
                then business_days(a.start_date, a.end_date, u.country_code)::float8
                    * case when a.half_day then 0.5 else 1 end
                when t.unit = 'day' then a.hours::float8 / 8
                else a.hours::float8 end) as amount,
            case when $1 = 'tl' or a.user_id = $2 then a.note end as note,
            (case when t.code = 'early' then 1 else q.amount end)::float8 as quota,
            absence_usage(a.user_id, t.id, 'approved', p.period_start, p.period_end)::float8 as used
         from absences a
         join users u on u.id = a.user_id
         join absence_types t on t.id = a.absence_type_id
         cross join lateral (
            select ps::date as period_start,
                (ps + case t.quota_period when 'month' then interval '1 month' else interval '1 year' end
                    - interval '1 day')::date as period_end
            from (select date_trunc(t.quota_period, a.start_date::date) as ps) x
         ) p
         left join absence_quotas q
            on q.user_id = a.user_id and q.absence_type_id = t.id and q.period_start = p.period_start
         where a.id = $3 or ($3::bigint is null and a.status = 'pending')
         order by a.start_date, a.id",
    )
    .bind(viewer.role.as_str())
    .bind(viewer.id)
    .bind(id)
    .fetch_all(pool)
    .await?;
    let dates = Dates::load(pool).await?;
    Ok(records
        .into_iter()
        .map(|record| InboxRow {
            id: record.id,
            period: period_text(
                dates,
                &record.unit,
                record.start_date,
                record.end_date,
                record.hours,
                record.half_day,
                times_of(record.start_time, record.end_time),
            ),
            amount: quantity(&record.type_unit, record.amount),
            status_label: status_label(&record.status),
            tone: status_tone(&record.status),
            pending: record.status == "pending",
            quota: record.quota.map_or("Sin cupo".to_string(), |quota| {
                quantity(&record.type_unit, quota)
            }),
            left_after: record.quota.map_or("-".to_string(), |quota| {
                quantity(&record.type_unit, quota - record.used - record.amount)
            }),
            used: quantity(&record.type_unit, record.used),
            person: record.person,
            type_name: record.type_name,
            note: record.note,
        })
        .collect())
}

pub async fn inbox(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<InboxPage, AppError> {
    Ok(InboxPage {
        rows: inbox_rows(&state.pool, &user, None).await?,
        nav: user.nav(),
    })
}

async fn decide(
    state: &AppState,
    user: &CurrentUser,
    id: i64,
    status: &str,
    message: &str,
) -> Result<Response, AppError> {
    let updated = sqlx::query(
        "update absences set status = $2, decided_by = $3, decided_at = now()
         where id = $1 and status = 'pending'",
    )
    .bind(id)
    .bind(status)
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    if updated.rows_affected() == 0 {
        let exists: bool =
            sqlx::query_scalar("select exists (select 1 from absences where id = $1)")
                .bind(id)
                .fetch_one(&state.pool)
                .await?;
        return Err(if exists {
            AppError::Conflict("La solicitud ya fue resuelta".to_string())
        } else {
            AppError::NotFound
        });
    }
    let row = inbox_rows(&state.pool, user, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)?;
    Ok((
        [("HX-Trigger", ui::toast_event(message))],
        InboxRowFragment { row },
    )
        .into_response())
}

pub async fn approve(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    decide(&state, &user, id, "approved", "Ausencia aprobada").await
}

pub async fn reject(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    decide(&state, &user, id, "rejected", "Ausencia rechazada").await
}
