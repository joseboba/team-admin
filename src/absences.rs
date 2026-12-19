use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::response::Redirect;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::Date;

use crate::auth::{AnyRole, Auth, CurrentUser, Nav, TlOnly, TlOrDev, TlOrManager};
use crate::calendar::{self, Cell, Dates, GridRow, Month};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

const MAX_HOURS: f64 = 8.0;
const MAX_QUOTA: f64 = 9999.99;

pub struct AbsenceLine {
    pub person: String,
    pub type_name: String,
    pub period: String,
    pub status_label: &'static str,
    pub tone: &'static str,
    pub note: Option<String>,
}

pub struct WeekLine {
    pub when: String,
    pub person: String,
    pub type_name: String,
    pub period: String,
    pub note: Option<String>,
}

pub struct BalanceRow {
    person: String,
    type_name: String,
    quota: String,
    used: String,
    pending: String,
    left: String,
}

pub struct TypeOption {
    id: i64,
    name: String,
    unit_label: &'static str,
}

pub struct MineRow {
    id: i64,
    type_name: String,
    period: String,
    status_label: &'static str,
    tone: &'static str,
    note: String,
    cancellable: bool,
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

pub struct TypeRow {
    id: i64,
    code: String,
    name: String,
    unit_label: &'static str,
    period_label: &'static str,
    active: bool,
}

pub struct QuotaHead {
    name: String,
    period_label: &'static str,
}

pub struct QuotaCell {
    type_id: i64,
    period_start: Date,
    amount: String,
}

pub struct QuotaRow {
    user_id: i64,
    name: String,
    cells: Vec<QuotaCell>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/mine.html")]
pub struct MinePage {
    nav: Option<Nav>,
    types: Vec<TypeOption>,
    rows: Vec<MineRow>,
    balances: Vec<BalanceRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/calendar.html")]
pub struct CalendarPage {
    nav: Option<Nav>,
    month: Month,
    grid: Vec<GridRow>,
    lines: Vec<AbsenceLine>,
}

#[derive(Template, WebTemplate)]
#[template(path = "absences/balances.html")]
pub struct BalancesPage {
    nav: Option<Nav>,
    year: i32,
    balances: Vec<BalanceRow>,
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

#[derive(Template, WebTemplate)]
#[template(path = "admin/absence_types.html")]
pub struct TypesPage {
    nav: Option<Nav>,
    rows: Vec<TypeRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/quotas.html")]
pub struct QuotasPage {
    nav: Option<Nav>,
    period: Date,
    heads: Vec<QuotaHead>,
    rows: Vec<QuotaRow>,
}

#[derive(Deserialize)]
pub struct RequestForm {
    absence_type_id: i64,
    start_date: String,
    end_date: String,
    hours: String,
    note: String,
}

#[derive(Deserialize)]
pub struct MonthQuery {
    month: Option<String>,
}

#[derive(Deserialize)]
pub struct YearQuery {
    year: Option<i32>,
}

#[derive(Deserialize)]
pub struct TypeForm {
    code: String,
    name: String,
    unit: String,
    quota_period: String,
}

#[derive(Deserialize)]
pub struct TypeUpdateForm {
    name: String,
    active: bool,
}

#[derive(Deserialize)]
pub struct PeriodQuery {
    period: Option<String>,
}

#[derive(Deserialize)]
pub struct QuotaForm {
    user_id: i64,
    absence_type_id: i64,
    period_start: String,
    amount: String,
}

#[derive(FromRow)]
struct BalanceRecord {
    person: String,
    type_name: String,
    unit: String,
    quota: Option<f64>,
    used: f64,
    pending: f64,
}

#[derive(FromRow)]
struct MineRecord {
    id: i64,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    status: String,
    note: Option<String>,
}

#[derive(FromRow)]
struct InboxRecord {
    id: i64,
    person: String,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    status: String,
    amount: f64,
    note: Option<String>,
    quota: Option<f64>,
    used: f64,
}

#[derive(FromRow)]
struct QuotaRecord {
    user_id: i64,
    person: String,
    type_id: i64,
    type_name: String,
    unit: String,
    quota_period: String,
    period_start: Date,
    amount: Option<f64>,
}

#[derive(FromRow)]
struct CalendarRecord {
    user_id: i64,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    status: String,
    note: Option<String>,
}

#[derive(FromRow)]
struct WeekRecord {
    person: String,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    note: Option<String>,
}

fn unit_label(unit: &str) -> &'static str {
    if unit == "hour" { "horas" } else { "días" }
}

fn period_label(period: &str) -> &'static str {
    if period == "month" {
        "mensual"
    } else {
        "anual"
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "pending" => "Pendiente",
        "approved" => "Aprobada",
        "rejected" => "Rechazada",
        _ => "Cancelada",
    }
}

fn status_tone(status: &str) -> &'static str {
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
    let value = round2(value);
    if unit == "hour" {
        format!("{value} h")
    } else {
        format!("{value} d")
    }
}

fn period_text(dates: Dates, unit: &str, start: Date, end: Date, hours: Option<f64>) -> String {
    match (unit, hours) {
        ("hour", Some(hours)) => format!("{} · {}", dates.day(start), quantity(unit, hours)),
        _ => dates.range(start, end),
    }
}

fn balance_rows(records: Vec<BalanceRecord>) -> Vec<BalanceRow> {
    records
        .into_iter()
        .map(|record| BalanceRow {
            quota: record.quota.map_or("Sin cupo".to_string(), |quota| {
                quantity(&record.unit, quota)
            }),
            left: record.quota.map_or("-".to_string(), |quota| {
                quantity(&record.unit, quota - record.used)
            }),
            used: quantity(&record.unit, record.used),
            pending: quantity(&record.unit, record.pending),
            person: record.person,
            type_name: record.type_name,
        })
        .collect()
}

async fn balances(
    pool: &PgPool,
    reference: Date,
    user: Option<i64>,
) -> Result<Vec<BalanceRow>, AppError> {
    let records: Vec<BalanceRecord> = sqlx::query_as(
        "select u.name as person, t.name as type_name, t.unit, q.amount::float8 as quota,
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
         left join absence_quotas q
            on q.user_id = u.id and q.absence_type_id = t.id and q.period_start = p.period_start
         where u.active and u.role in ('tl', 'dev') and t.active
           and ($1::bigint is null or u.id = $1)
         order by u.name, t.id",
    )
    .bind(user)
    .bind(reference)
    .fetch_all(pool)
    .await?;
    Ok(balance_rows(records))
}

async fn active_types(pool: &PgPool) -> Result<Vec<TypeOption>, AppError> {
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("select id, name, unit from absence_types where active order by id")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, unit)| TypeOption {
            id,
            name,
            unit_label: unit_label(&unit),
        })
        .collect())
}

pub async fn mine(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
) -> Result<MinePage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let dates = Dates::new(today);
    let records: Vec<MineRecord> = sqlx::query_as(
        "select a.id, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.status, a.note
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
            ),
            status_label: status_label(&record.status),
            tone: status_tone(&record.status),
            cancellable: record.status == "pending",
            note: record.note.unwrap_or_default(),
            type_name: record.type_name,
        })
        .collect();
    Ok(MinePage {
        nav: user.nav(),
        types: active_types(&state.pool).await?,
        rows,
        balances: balances(&state.pool, today, Some(user.id)).await?,
    })
}

pub async fn request(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Form(form): Form<RequestForm>,
) -> Result<Redirect, AppError> {
    let unit: Option<String> =
        sqlx::query_scalar("select unit from absence_types where id = $1 and active")
            .bind(form.absence_type_id)
            .fetch_optional(&state.pool)
            .await?;
    let unit = unit.ok_or_else(|| AppError::Validation("El tipo no es válido".to_string()))?;
    let start = forms::parse_date(&form.start_date)?;
    let end = if form.end_date.trim().is_empty() {
        start
    } else {
        forms::parse_date(&form.end_date)?
    };
    if end < start {
        return Err(AppError::Validation(
            "La fecha final no puede ser anterior a la inicial".to_string(),
        ));
    }
    let hours = if unit == "hour" {
        if end != start {
            return Err(AppError::Validation(
                "Un early se registra en un solo día".to_string(),
            ));
        }
        let hours = forms::parse_amount(&form.hours, "Las horas", MAX_HOURS)?;
        if hours <= 0.0 {
            return Err(AppError::Validation(
                "Las horas deben ser mayores que 0".to_string(),
            ));
        }
        Some(format!("{hours:.2}"))
    } else {
        None
    };
    let note = forms::opt_text(&form.note);
    if note.as_ref().is_some_and(|text| text.chars().count() > 500) {
        return Err(AppError::Validation(
            "La nota admite hasta 500 caracteres".to_string(),
        ));
    }
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours, note)
         values ($1, $2, $3, $4, $5, $6::text::numeric, $7)",
    )
    .bind(user.id)
    .bind(form.absence_type_id)
    .bind(unit)
    .bind(start)
    .bind(end)
    .bind(hours)
    .bind(note)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/absences"))
}

pub async fn cancel(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Path(id): Path<i64>,
) -> Result<Redirect, AppError> {
    let row: Option<(i64, String)> =
        sqlx::query_as("select user_id, status from absences where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let (owner, status) = row.ok_or(AppError::NotFound)?;
    if owner != user.id {
        return Err(AppError::Forbidden);
    }
    if status != "pending" {
        return Err(AppError::Conflict(
            "Solo se puede cancelar una solicitud pendiente".to_string(),
        ));
    }
    sqlx::query("update absences set status = 'cancelled' where id = $1 and status = 'pending'")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/absences"))
}

fn grid_cell(day: Date, absences: &[&CalendarRecord], holiday: Option<&String>) -> Cell {
    let absence = absences
        .iter()
        .find(|record| record.start_date <= day && record.end_date >= day);
    if let Some(record) = absence {
        let pending = record.status == "pending";
        let text = if record.unit == "hour" {
            format!("{} h", round2(record.hours.unwrap_or_default()))
        } else {
            record.type_name.chars().take(1).collect()
        };
        return Cell {
            class: if pending { "is-amber" } else { "is-teal" },
            text,
            title: format!("{} · {}", record.type_name, status_label(&record.status)),
        };
    }
    if let Some(name) = holiday {
        return Cell {
            class: "is-neutral",
            text: "F".to_string(),
            title: name.clone(),
        };
    }
    Cell {
        class: if calendar::is_weekend(day) {
            "is-weekend"
        } else {
            ""
        },
        text: String::new(),
        title: String::new(),
    }
}

pub async fn calendar_page(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<MonthQuery>,
) -> Result<CalendarPage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let dates = Dates::new(today);
    let month = Month::from_query(query.month.as_deref(), today)?;
    let people: Vec<(i64, String, String)> = sqlx::query_as(
        "select id, name, country_code from users
         where active and role in ('tl', 'dev') order by name",
    )
    .fetch_all(&state.pool)
    .await?;
    let records: Vec<CalendarRecord> = sqlx::query_as(
        "select a.user_id, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.status,
            case when $3 = 'tl' or a.user_id = $4 then a.note end as note
         from absences a
         join absence_types t on t.id = a.absence_type_id
         join users u on u.id = a.user_id
         where u.active and a.status in ('pending', 'approved')
           and a.start_date <= $2 and a.end_date >= $1
         order by a.start_date, a.id",
    )
    .bind(month.first)
    .bind(month.last)
    .bind(user.role.as_str())
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let holidays: Vec<(String, Date, String)> =
        sqlx::query_as("select country_code, day, name from holidays where day between $1 and $2")
            .bind(month.first)
            .bind(month.last)
            .fetch_all(&state.pool)
            .await?;

    let grid = people
        .iter()
        .map(|(id, name, country)| {
            let own: Vec<&CalendarRecord> = records
                .iter()
                .filter(|record| record.user_id == *id)
                .collect();
            let cells = month
                .days()
                .map(|day| {
                    let holiday = holidays
                        .iter()
                        .find(|(code, date, _)| code == country && *date == day)
                        .map(|(_, _, name)| name);
                    grid_cell(day, &own, holiday)
                })
                .collect();
            GridRow {
                label: format!("{name} ({country})"),
                cells,
            }
        })
        .collect();
    let lines = records
        .into_iter()
        .filter_map(|record| {
            let person = people.iter().find(|(id, _, _)| *id == record.user_id)?;
            Some(AbsenceLine {
                person: person.1.clone(),
                period: period_text(
                    dates,
                    &record.unit,
                    record.start_date,
                    record.end_date,
                    record.hours,
                ),
                status_label: status_label(&record.status),
                tone: status_tone(&record.status),
                note: record.note,
                type_name: record.type_name,
            })
        })
        .collect();
    Ok(CalendarPage {
        nav: user.nav(),
        month,
        grid,
        lines,
    })
}

pub async fn week_absences(pool: &PgPool, viewer: &CurrentUser) -> Result<Vec<WeekLine>, AppError> {
    let records: Vec<WeekRecord> = sqlx::query_as(
        "select u.name as person, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours,
            case when $1 = 'tl' or a.user_id = $2 then a.note end as note
         from absences a
         join users u on u.id = a.user_id
         join absence_types t on t.id = a.absence_type_id
         where a.status = 'approved'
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
            ),
            person: record.person,
            type_name: record.type_name,
            note: record.note,
        })
        .collect())
}

pub async fn pending_count(pool: &PgPool) -> Result<i64, AppError> {
    Ok(
        sqlx::query_scalar("select count(*) from absences where status = 'pending'")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn team_balances(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrManager>,
    Query(query): Query<YearQuery>,
) -> Result<BalancesPage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let year = query.year.unwrap_or_else(|| today.year());
    let reference = if year == today.year() {
        today
    } else {
        Date::from_calendar_date(year, time::Month::December, 31)
            .map_err(|_| AppError::Validation("El año no es válido".to_string()))?
    };
    Ok(BalancesPage {
        nav: user.nav(),
        year,
        balances: balances(&state.pool, reference, None).await?,
    })
}

async fn inbox_rows(
    pool: &PgPool,
    viewer: &CurrentUser,
    id: Option<i64>,
) -> Result<Vec<InboxRow>, AppError> {
    let records: Vec<InboxRecord> = sqlx::query_as(
        "select a.id, u.name as person, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.status,
            (case when a.unit = 'day'
                then business_days(a.start_date, a.end_date, u.country_code)::float8
                else a.hours::float8 end) as amount,
            case when $1 = 'tl' or a.user_id = $2 then a.note end as note,
            q.amount::float8 as quota,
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
            ),
            amount: quantity(&record.unit, record.amount),
            status_label: status_label(&record.status),
            tone: status_tone(&record.status),
            pending: record.status == "pending",
            quota: record.quota.map_or("Sin cupo".to_string(), |quota| {
                quantity(&record.unit, quota)
            }),
            left_after: record.quota.map_or("-".to_string(), |quota| {
                quantity(&record.unit, quota - record.used - record.amount)
            }),
            used: quantity(&record.unit, record.used),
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
) -> Result<InboxRowFragment, AppError> {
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
    Ok(InboxRowFragment { row })
}

pub async fn approve(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<InboxRowFragment, AppError> {
    decide(&state, &user, id, "approved").await
}

pub async fn reject(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<InboxRowFragment, AppError> {
    decide(&state, &user, id, "rejected").await
}

pub async fn types_list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<TypesPage, AppError> {
    let rows: Vec<(i64, String, String, String, String, bool)> = sqlx::query_as(
        "select id, code, name, unit, quota_period, active from absence_types order by id",
    )
    .fetch_all(&state.pool)
    .await?;
    let rows = rows
        .into_iter()
        .map(|(id, code, name, unit, period, active)| TypeRow {
            id,
            code,
            name,
            unit_label: unit_label(&unit),
            period_label: period_label(&period),
            active,
        })
        .collect();
    Ok(TypesPage {
        nav: user.nav(),
        rows,
    })
}

pub async fn type_create(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<TypeForm>,
) -> Result<Redirect, AppError> {
    let code = forms::required_text(&form.code, "El código", 30)?;
    if !code.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
        return Err(AppError::Validation(
            "El código solo admite letras minúsculas y guion bajo".to_string(),
        ));
    }
    let name = forms::required_text(&form.name, "El nombre", 60)?;
    if !matches!(form.unit.as_str(), "day" | "hour") {
        return Err(AppError::Validation("La unidad no es válida".to_string()));
    }
    if !matches!(form.quota_period.as_str(), "month" | "year") {
        return Err(AppError::Validation("El periodo no es válido".to_string()));
    }
    sqlx::query(
        "insert into absence_types (code, name, unit, quota_period) values ($1, $2, $3, $4)",
    )
    .bind(code)
    .bind(name)
    .bind(form.unit)
    .bind(form.quota_period)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/absence-types"))
}

pub async fn type_update(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<TypeUpdateForm>,
) -> Result<Redirect, AppError> {
    let name = forms::required_text(&form.name, "El nombre", 60)?;
    let result = sqlx::query("update absence_types set name = $2, active = $3 where id = $1")
        .bind(id)
        .bind(name)
        .bind(form.active)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Redirect::to("/admin/absence-types"))
}

pub async fn quotas(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Query(query): Query<PeriodQuery>,
) -> Result<QuotasPage, AppError> {
    let period = match query.period.as_deref() {
        Some(value) if !value.trim().is_empty() => forms::parse_date(value)?,
        _ => calendar::today(&state.pool).await?,
    };
    let records: Vec<QuotaRecord> = sqlx::query_as(
        "select u.id as user_id, u.name as person, t.id as type_id, t.name as type_name,
                t.unit, t.quota_period, p.period_start, q.amount::float8 as amount
             from users u
             cross join absence_types t
             cross join lateral (
                select date_trunc(t.quota_period, $1::date)::date as period_start
             ) p
             left join absence_quotas q
                on q.user_id = u.id and q.absence_type_id = t.id and q.period_start = p.period_start
             where u.active and u.role in ('tl', 'dev') and t.active
             order by u.name, u.id, t.id",
    )
    .bind(period)
    .fetch_all(&state.pool)
    .await?;
    let mut heads = Vec::new();
    let mut rows: Vec<QuotaRow> = Vec::new();
    for record in records {
        if rows.last().is_none_or(|row| row.user_id != record.user_id) {
            rows.push(QuotaRow {
                user_id: record.user_id,
                name: record.person,
                cells: Vec::new(),
            });
        }
        if rows.len() == 1 {
            heads.push(QuotaHead {
                name: format!("{} ({})", record.type_name, unit_label(&record.unit)),
                period_label: period_label(&record.quota_period),
            });
        }
        if let Some(row) = rows.last_mut() {
            row.cells.push(QuotaCell {
                type_id: record.type_id,
                period_start: record.period_start,
                amount: record
                    .amount
                    .map(|amount| amount.to_string())
                    .unwrap_or_default(),
            });
        }
    }
    Ok(QuotasPage {
        nav: user.nav(),
        period,
        heads,
        rows,
    })
}

pub async fn quota_save(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<QuotaForm>,
) -> Result<Redirect, AppError> {
    let quota_period: Option<String> =
        sqlx::query_scalar("select quota_period from absence_types where id = $1")
            .bind(form.absence_type_id)
            .fetch_optional(&state.pool)
            .await?;
    let quota_period =
        quota_period.ok_or_else(|| AppError::Validation("El tipo no es válido".to_string()))?;
    let period_start = forms::parse_date(&form.period_start)?;
    let aligned = period_start.day() == 1
        && (quota_period == "month" || period_start.month() == time::Month::January);
    if !aligned {
        return Err(AppError::Validation(
            "El inicio del periodo no corresponde al tipo de cupo".to_string(),
        ));
    }
    let amount = forms::parse_amount(&form.amount, "El cupo", MAX_QUOTA)?;
    sqlx::query(
        "insert into absence_quotas (user_id, absence_type_id, period_start, amount)
         values ($1, $2, $3, $4::text::numeric)
         on conflict (user_id, absence_type_id, period_start) do update set amount = excluded.amount",
    )
    .bind(form.user_id)
    .bind(form.absence_type_id)
    .bind(period_start)
    .bind(format!("{amount:.2}"))
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!(
        "/admin/quotas?period={period_start}"
    )))
}
