use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::{Date, Time};

use crate::absences::{self, period_text, status_label, status_tone};
use crate::auth::{AnyRole, Auth, CurrentUser, Nav, Role, TlOrDev};
use crate::calendar::{self, Dates, Month};
use crate::deliverables;
use crate::error::AppError;
use crate::forms;
use crate::holidays;
use crate::jira::{self, SyncStatus, Trigger};
use crate::state::AppState;
use crate::ui::Htmx;

const SHORT_TITLE_CHARS: usize = 18;
const MAX_MARKS: usize = 3;
const WEEKDAYS: [&str; 7] = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"];

const FILTERS: [(&str, &str, &str); 4] = [
    ("absences", "Ausencias", "teal"),
    ("holidays", "Festivos", "violet"),
    ("internal", "Fechas internas", "amber"),
    ("due", "Vencimientos", "coral"),
];

pub struct FilterChip {
    label: &'static str,
    color: &'static str,
    on: bool,
    href: String,
}

pub struct Mark {
    color: String,
    text: String,
    title: String,
    pending: bool,
    more: bool,
}

pub struct GridDay {
    number: u8,
    filler: bool,
    weekend: bool,
    today: bool,
    selected: bool,
    date: String,
    label: String,
    href: String,
    marks: Vec<Mark>,
}

pub struct Item {
    color: String,
    title: String,
    detail: String,
    status: Option<(&'static str, &'static str)>,
    pending: bool,
    link: Option<String>,
    edit: Option<String>,
    delete: Option<(String, &'static str)>,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/index.html")]
struct CalendarPage {
    nav: Option<Nav>,
    title: String,
    prev_href: String,
    next_href: String,
    today_href: String,
    filters: Vec<FilterChip>,
    weekdays: [&'static str; 7],
    days: Vec<GridDay>,
    panel_html: String,
    selected: String,
    can_create: bool,
    create_label: &'static str,
    jira_status: Option<SyncStatus>,
}

#[derive(Template)]
#[template(path = "home/_panel.html")]
pub struct Panel {
    oob: bool,
    date: String,
    title: String,
    count_label: String,
    create_href: Option<String>,
    items: Vec<Item>,
}

#[derive(Deserialize)]
pub struct MonthQuery {
    pub month: Option<String>,
}

#[derive(Deserialize)]
pub struct HomeQuery {
    month: Option<String>,
    hide: Option<String>,
    day: Option<String>,
}

#[derive(Deserialize)]
pub struct DayQuery {
    date: String,
    hide: Option<String>,
}

#[derive(Deserialize)]
pub struct NewQuery {
    kind: Option<String>,
    date: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Absences,
    Holidays,
    Internal,
    Due,
}

impl Group {
    fn key(self) -> &'static str {
        match self {
            Group::Absences => "absences",
            Group::Holidays => "holidays",
            Group::Internal => "internal",
            Group::Due => "due",
        }
    }
}

struct Activity {
    group: Group,
    start: Date,
    end: Date,
    skip_weekends: bool,
    color: String,
    mark: String,
    title: String,
    detail: String,
    status: Option<(&'static str, &'static str)>,
    pending: bool,
    link: Option<String>,
    edit: Option<String>,
    delete: Option<(String, &'static str)>,
}

struct Hidden(Vec<&'static str>);

impl Hidden {
    fn parse(value: Option<&str>) -> Hidden {
        let keys = value.unwrap_or_default().split(',');
        Hidden(
            FILTERS
                .iter()
                .map(|(key, _, _)| *key)
                .filter(|key| keys.clone().any(|candidate| candidate == *key))
                .collect(),
        )
    }

    fn contains(&self, group: Group) -> bool {
        self.0.contains(&group.key())
    }

    fn query(&self, toggled: Option<&str>) -> String {
        let keys: Vec<&str> = FILTERS
            .iter()
            .map(|(key, _, _)| *key)
            .filter(|key| self.0.contains(key) != (toggled == Some(*key)))
            .collect();
        keys.join(",")
    }
}

#[derive(FromRow)]
struct AbsenceRecord {
    id: i64,
    user_id: i64,
    person: String,
    type_name: String,
    color: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    start_time: Option<Time>,
    end_time: Option<Time>,
    status: String,
    note: Option<String>,
}

#[derive(FromRow)]
struct HolidayRecord {
    country_code: String,
    day: Date,
    name: String,
    country: String,
    color: Option<String>,
}

#[derive(FromRow)]
struct DeliverableRecord {
    id: i64,
    title: String,
    jira_key: Option<String>,
    owner: Option<String>,
    status: String,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    delivered_on: Option<Date>,
    color: Option<String>,
}

fn href(month: &str, hidden: &Hidden) -> String {
    let hide = hidden.query(None);
    if hide.is_empty() {
        format!("/?month={month}")
    } else {
        format!("/?month={month}&hide={hide}")
    }
}

fn short_label(record: &DeliverableRecord) -> String {
    match &record.jira_key {
        Some(key) => key.clone(),
        None if record.title.chars().count() > SHORT_TITLE_CHARS => {
            let head: String = record.title.chars().take(SHORT_TITLE_CHARS).collect();
            format!("{}…", head.trim_end())
        }
        None => record.title.clone(),
    }
}

async fn absence_activities(
    pool: &PgPool,
    viewer: &CurrentUser,
    dates: Dates,
    from: Date,
    to: Date,
) -> Result<Vec<Activity>, AppError> {
    let records: Vec<AbsenceRecord> = sqlx::query_as(
        "select a.id, a.user_id, u.name as person, t.name as type_name,
            coalesce(a.color, t.color) as color, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.start_time, a.end_time, a.status,
            case when $3 = 'tl' or a.user_id = $4 then a.note end as note
         from absences a
         join users u on u.id = a.user_id
         join absence_types t on t.id = a.absence_type_id
         where u.active
           and a.start_date <= $2 and a.end_date >= $1
           and (a.status = 'approved'
                or (a.status = 'pending' and ($3 in ('tl', 'manager') or a.user_id = $4)))
         order by a.start_date, u.name, a.id",
    )
    .bind(from)
    .bind(to)
    .bind(viewer.role.as_str())
    .bind(viewer.id)
    .fetch_all(pool)
    .await?;
    Ok(records
        .into_iter()
        .map(|record| {
            let short = calendar::short_name(&record.person);
            let mark = match (record.unit.as_str(), record.hours) {
                ("hour", Some(hours)) => format!("{short} · {} h", absences::round2(hours)),
                _ => short,
            };
            let times = record.start_time.zip(record.end_time);
            let when = period_text(
                dates,
                &record.unit,
                record.start_date,
                record.end_date,
                record.hours,
                times,
            );
            let detail = match &record.note {
                Some(note) => format!("{when} · {note}"),
                None => when,
            };
            Activity {
                group: Group::Absences,
                start: record.start_date,
                end: record.end_date,
                skip_weekends: true,
                color: record.color,
                mark,
                title: format!("{} · {}", record.person, record.type_name),
                detail,
                status: Some((status_label(&record.status), status_tone(&record.status))),
                pending: record.status == "pending",
                link: None,
                edit: absences::can_edit_absence(viewer, record.user_id, &record.status)
                    .then(|| format!("/absences/{}/edit", record.id)),
                delete: absences::delete_label_for(viewer, record.user_id, &record.status)
                    .map(|label| (format!("/absences/{}/delete", record.id), label)),
            }
        })
        .collect())
}

async fn holiday_activities(
    pool: &PgPool,
    viewer: &CurrentUser,
    dates: Dates,
    from: Date,
    to: Date,
) -> Result<Vec<Activity>, AppError> {
    let records: Vec<HolidayRecord> = sqlx::query_as(
        "select h.country_code, h.day, h.name, c.name as country, h.color
         from holidays h
         join countries c on c.code = h.country_code
         where h.day between $1 and $2
           and ($3 <> 'dev'
                or h.country_code = (select country_code from users where id = $4))
         order by h.day, h.country_code",
    )
    .bind(from)
    .bind(to)
    .bind(viewer.role.as_str())
    .bind(viewer.id)
    .fetch_all(pool)
    .await?;
    let is_tl = viewer.role == Role::Tl;
    Ok(records
        .into_iter()
        .map(|record| {
            let base = format!("/holidays/{}/{}", record.country_code, record.day);
            Activity {
                group: Group::Holidays,
                start: record.day,
                end: record.day,
                color: record.color.unwrap_or_else(|| "violet".to_string()),
                mark: format!("{} · {}", record.name, record.country_code),
                title: record.name,
                detail: format!("{} · {}", dates.day(record.day), record.country),
                edit: is_tl.then(|| format!("{base}/edit")),
                delete: is_tl.then(|| (format!("{base}/delete"), "Eliminar")),
                ..Activity::blank()
            }
        })
        .collect())
}

async fn deliverable_activities(
    pool: &PgPool,
    viewer: &CurrentUser,
    dates: Dates,
    from: Date,
    to: Date,
) -> Result<Vec<Activity>, AppError> {
    let owner = (viewer.role == Role::Dev).then_some(viewer.id);
    let records: Vec<DeliverableRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, u.name as owner, d.status, d.committed_date,
            d.internal_date, d.delivered_on, d.color
         from deliverables d left join users u on u.id = d.owner_id
         where d.status <> 'cancelled'
           and ($1::bigint is null or d.owner_id = $1)
           and (d.committed_date between $2 and $3 or d.internal_date between $2 and $3
                or d.delivered_on between $2 and $3)
         order by coalesce(d.committed_date, d.internal_date, d.delivered_on), d.id",
    )
    .bind(owner)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    let is_tl = viewer.role == Role::Tl;
    let mut activities = Vec::new();
    for record in &records {
        let open = matches!(record.status.as_str(), "todo" | "in_progress" | "in_review");
        let label = short_label(record);
        let name = record
            .owner
            .clone()
            .unwrap_or_else(|| "Sin responsable".to_string());
        let candidates = [
            (
                Group::Due,
                "Vence",
                "coral",
                record.committed_date.filter(|_| open),
                "Fecha comprometida",
            ),
            (
                Group::Internal,
                "Interna",
                "amber",
                record.internal_date.filter(|_| open),
                "Fecha interna",
            ),
            (
                Group::Due,
                "Entregado",
                "green",
                record.delivered_on.filter(|_| record.status == "delivered"),
                "Entrega",
            ),
        ];
        for (group, prefix, tone, date, kind) in candidates {
            let Some(date) = date else { continue };
            let cancel =
                is_tl && deliverables::cancellable(&record.status, record.jira_key.is_some());
            activities.push(Activity {
                group,
                start: date,
                end: date,
                color: record.color.clone().unwrap_or_else(|| tone.to_string()),
                mark: format!("{prefix} · {label}"),
                title: record.title.clone(),
                detail: format!("{kind} · {} · {name}", dates.day(date)),
                status: Some((
                    deliverables::status_label(&record.status),
                    deliverables::status_tone(&record.status),
                )),
                link: Some(format!("/deliverables/{}", record.id)),
                edit: is_tl.then(|| format!("/deliverables/{}/edit", record.id)),
                delete: cancel.then(|| {
                    (
                        format!("/deliverables/{}/delete", record.id),
                        "Cancelar entregable",
                    )
                }),
                ..Activity::blank()
            });
        }
    }
    Ok(activities)
}

impl Activity {
    fn blank() -> Activity {
        Activity {
            group: Group::Absences,
            start: Date::MIN,
            end: Date::MIN,
            skip_weekends: false,
            color: String::new(),
            mark: String::new(),
            title: String::new(),
            detail: String::new(),
            status: None,
            pending: false,
            link: None,
            edit: None,
            delete: None,
        }
    }

    fn covers(&self, day: Date) -> bool {
        self.start <= day && self.end >= day && !(self.skip_weekends && calendar::is_weekend(day))
    }
}

async fn activities(
    pool: &PgPool,
    viewer: &CurrentUser,
    from: Date,
    to: Date,
    hidden: &Hidden,
) -> Result<Vec<Activity>, AppError> {
    let dates = Dates::load(pool).await?;
    let mut all = Vec::new();
    if !hidden.contains(Group::Holidays) {
        all.extend(holiday_activities(pool, viewer, dates, from, to).await?);
    }
    let deliverables = deliverable_activities(pool, viewer, dates, from, to).await?;
    all.extend(
        deliverables
            .into_iter()
            .filter(|activity| !hidden.contains(activity.group)),
    );
    if !hidden.contains(Group::Absences) {
        all.extend(absence_activities(pool, viewer, dates, from, to).await?);
    }
    Ok(all)
}

fn count_label(count: usize, fallback: String) -> String {
    match count {
        0 => fallback,
        1 => "1 actividad".to_string(),
        many => format!("{many} actividades"),
    }
}

fn panel_for(
    date: Date,
    activities: &[Activity],
    viewer: &CurrentUser,
    oob: bool,
) -> Result<String, AppError> {
    let items: Vec<Item> = activities
        .iter()
        .filter(|activity| activity.covers(date))
        .map(|activity| Item {
            color: activity.color.clone(),
            title: activity.title.clone(),
            detail: activity.detail.clone(),
            status: activity.status,
            pending: activity.pending,
            link: activity.link.clone(),
            edit: activity.edit.clone(),
            delete: activity.delete.clone(),
        })
        .collect();
    let fallback = format!("{} de {}", calendar::month_name(date), date.year());
    Panel {
        oob,
        date: date.to_string(),
        title: calendar::day_title(date),
        count_label: count_label(items.len(), fallback),
        create_href: can_create(viewer).then(|| format!("/calendar/new?date={date}")),
        items,
    }
    .render()
    .map_err(|error| AppError::Internal(error.to_string()))
}

fn can_create(viewer: &CurrentUser) -> bool {
    viewer.role != Role::Manager
}

fn grid(
    month: &Month,
    today: Date,
    selected: Date,
    activities: &[Activity],
    hidden: &Hidden,
) -> Vec<GridDay> {
    let offset = month.first.weekday().number_days_from_monday();
    let fillers = (0..offset).map(|_| GridDay {
        number: 0,
        filler: true,
        weekend: false,
        today: false,
        selected: false,
        date: String::new(),
        label: String::new(),
        href: String::new(),
        marks: Vec::new(),
    });
    let hide = hidden.query(None);
    let days = month.days().map(|date| {
        let covering: Vec<&Activity> = activities
            .iter()
            .filter(|activity| activity.covers(date))
            .collect();
        let total = covering.len();
        let mut marks: Vec<Mark> = covering
            .iter()
            .take(MAX_MARKS)
            .map(|activity| Mark {
                color: activity.color.clone(),
                text: activity.mark.clone(),
                title: activity.title.clone(),
                pending: activity.pending,
                more: false,
            })
            .collect();
        if total > MAX_MARKS {
            marks.push(Mark {
                color: "slate".to_string(),
                text: format!("+{} más", total - MAX_MARKS),
                title: format!("{} actividades en total", total),
                pending: false,
                more: true,
            });
        }
        let query = if hide.is_empty() {
            format!("/calendar/day?date={date}")
        } else {
            format!("/calendar/day?date={date}&hide={hide}")
        };
        GridDay {
            number: date.day(),
            filler: false,
            weekend: calendar::is_weekend(date),
            today: date == today,
            selected: date == selected,
            date: date.to_string(),
            label: format!(
                "{} de {}, {}",
                date.day(),
                calendar::month_name(date),
                count_label(total, "sin actividades".to_string())
            ),
            href: query,
            marks,
        }
    });
    fillers.chain(days).collect()
}

fn selected_day(month: &Month, today: Date, requested: Option<&str>) -> Date {
    let requested = requested
        .and_then(|value| forms::parse_date(value).ok())
        .filter(|date| *date >= month.first && *date <= month.last);
    requested.unwrap_or(if today >= month.first && today <= month.last {
        today
    } else {
        month.first
    })
}

pub async fn home(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<HomeQuery>,
) -> Result<Response, AppError> {
    let pool = &state.pool;
    let mut jira_status = None;
    if user.role == Role::Tl && state.jira.is_some() {
        if jira::sync_ready(&state).await?
            && jira::sync_is_stale(pool, state.config.jira_sync_interval_minutes).await?
        {
            jira::spawn_sync(state.clone(), Trigger::Login);
        }
        jira_status = Some(jira::sync_status(&state).await?);
    }
    let today = calendar::today(pool).await?;
    let month = Month::from_query(query.month.as_deref(), today)?;
    let hidden = Hidden::parse(query.hide.as_deref());
    let selected = selected_day(&month, today, query.day.as_deref());
    let activities = activities(pool, &user, month.first, month.last, &hidden).await?;
    let filters = FILTERS
        .iter()
        .map(|(key, label, color)| FilterChip {
            label,
            color,
            on: !hidden.0.contains(key),
            href: {
                let hide = hidden.query(Some(key));
                if hide.is_empty() {
                    format!("/?month={}", month.key)
                } else {
                    format!("/?month={}&hide={hide}", month.key)
                }
            },
        })
        .collect();
    let create_label = if user.role == Role::Dev {
        "Nueva ausencia"
    } else {
        "Nueva actividad"
    };
    Ok(CalendarPage {
        nav: user.nav(),
        title: month.title.clone(),
        prev_href: href(&month.prev, &hidden),
        next_href: href(&month.next, &hidden),
        today_href: href(&calendar::month_key(today), &hidden),
        filters,
        weekdays: WEEKDAYS,
        days: grid(&month, today, selected, &activities, &hidden),
        panel_html: panel_for(selected, &activities, &user, false)?,
        selected: selected.to_string(),
        can_create: can_create(&user),
        create_label,
        jira_status,
    }
    .into_response())
}

pub async fn day_panel(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<DayQuery>,
) -> Result<Response, AppError> {
    let date = forms::parse_date(&query.date)?;
    let hidden = Hidden::parse(query.hide.as_deref());
    let activities = activities(&state.pool, &user, date, date, &hidden).await?;
    Ok(Html(panel_for(date, &activities, &user, true)?).into_response())
}

pub async fn new_activity(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Query(query): Query<NewQuery>,
) -> Result<Response, AppError> {
    let kind = if user.role == Role::Tl {
        query.kind.as_deref().unwrap_or("absence")
    } else {
        "absence"
    };
    match kind {
        "holiday" => holidays::new_form_for(&state, &user, htmx, query.date, true).await,
        "deliverable" => deliverables::new_form_for(&state, &user, htmx, query.date, true).await,
        "absence" => absences::new_form_for(&state, &user, htmx, query.date, true).await,
        _ => Ok((StatusCode::UNPROCESSABLE_ENTITY, "tipo no válido").into_response()),
    }
}

pub async fn redirect_to_month(
    state: &AppState,
    month: Option<&str>,
) -> Result<Redirect, AppError> {
    let today = calendar::today(&state.pool).await?;
    let month = Month::from_query(month, today)?;
    Ok(Redirect::to(&format!("/?month={}", month.key)))
}
