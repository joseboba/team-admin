use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::Date;

use crate::absences::{self, WeekLine};
use crate::auth::{AnyRole, Auth, CurrentUser, Nav, Role};
use crate::calendar::{self, Dates, Day, Mark, Month};
use crate::deliverables;
use crate::error::AppError;
use crate::holidays;
use crate::jira::{self, SyncStatus, Trigger};
use crate::state::AppState;

const SHORT_TITLE_CHARS: usize = 18;
const UPCOMING_LIMIT: i64 = 5;
const DUE_SOON_DAYS: i32 = 14;

pub struct Stat {
    value: String,
    label: &'static str,
    href: Option<String>,
}

pub struct UpcomingLine {
    when: String,
    title: String,
    key: Option<String>,
    owner: String,
    internal: Option<String>,
    original: Option<String>,
}

pub struct Planner {
    month: Month,
    days: Vec<Day>,
    week: Vec<WeekLine>,
    upcoming: Vec<UpcomingLine>,
    stats: Vec<Stat>,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/tl.html")]
struct TlHome {
    nav: Option<Nav>,
    planner: Planner,
    unreviewed_month: Option<String>,
    jira_status: Option<SyncStatus>,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/manager.html")]
struct ManagerHome {
    nav: Option<Nav>,
    planner: Planner,
}

#[derive(Template, WebTemplate)]
#[template(path = "home/dev.html")]
struct DevHome {
    nav: Option<Nav>,
    planner: Planner,
}

#[derive(Deserialize)]
pub struct HomeQuery {
    month: Option<String>,
}

#[derive(FromRow)]
struct MonthAbsence {
    person: String,
    type_name: String,
    unit: String,
    start_date: Date,
    end_date: Date,
    hours: Option<f64>,
    status: String,
}

#[derive(FromRow)]
struct MonthDeliverable {
    title: String,
    jira_key: Option<String>,
    status: String,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    delivered_on: Option<Date>,
}

#[derive(FromRow)]
struct UpcomingRecord {
    title: String,
    jira_key: Option<String>,
    owner: Option<String>,
    committed_date: Date,
    internal_date: Option<Date>,
    original_committed: Option<Date>,
}

fn visible_owner(viewer: &CurrentUser) -> Option<i64> {
    match viewer.role {
        Role::Dev => Some(viewer.id),
        Role::Tl | Role::Manager => None,
    }
}

fn deliverable_label(deliverable: &MonthDeliverable) -> String {
    match &deliverable.jira_key {
        Some(key) => key.clone(),
        None if deliverable.title.chars().count() > SHORT_TITLE_CHARS => {
            let head: String = deliverable.title.chars().take(SHORT_TITLE_CHARS).collect();
            format!("{}…", head.trim_end())
        }
        None => deliverable.title.clone(),
    }
}

fn deliverable_mark(tone: &'static str, prefix: &str, deliverable: &MonthDeliverable) -> Mark {
    let detail = match &deliverable.jira_key {
        Some(key) => format!("{key} · {}", deliverable.title),
        None => deliverable.title.clone(),
    };
    Mark {
        tone,
        text: format!("{prefix} · {}", deliverable_label(deliverable)),
        title: format!("{prefix} · {detail}"),
    }
}

fn deliverable_marks(deliverables: &[MonthDeliverable], day: Date) -> Vec<Mark> {
    let open = |deliverable: &&MonthDeliverable| {
        matches!(
            deliverable.status.as_str(),
            "todo" | "in_progress" | "in_review"
        )
    };
    let due = deliverables
        .iter()
        .filter(open)
        .filter(|deliverable| deliverable.committed_date == Some(day))
        .map(|deliverable| deliverable_mark("is-red", "Vence", deliverable));
    let internal = deliverables
        .iter()
        .filter(open)
        .filter(|deliverable| deliverable.internal_date == Some(day))
        .map(|deliverable| deliverable_mark("is-amber", "Interna", deliverable));
    let delivered = deliverables
        .iter()
        .filter(|deliverable| {
            deliverable.status == "delivered" && deliverable.delivered_on == Some(day)
        })
        .map(|deliverable| deliverable_mark("is-green", "Entregado", deliverable));
    due.chain(internal).chain(delivered).collect()
}

async fn month_deliverables(
    pool: &PgPool,
    viewer: &CurrentUser,
    month: &Month,
) -> Result<Vec<MonthDeliverable>, AppError> {
    Ok(sqlx::query_as(
        "select title, jira_key, status, committed_date, internal_date, delivered_on
         from deliverables
         where status <> 'cancelled'
           and ($1::bigint is null or owner_id = $1)
           and (committed_date between $2 and $3 or internal_date between $2 and $3
                or delivered_on between $2 and $3)
         order by coalesce(committed_date, internal_date, delivered_on), id",
    )
    .bind(visible_owner(viewer))
    .bind(month.first)
    .bind(month.last)
    .fetch_all(pool)
    .await?)
}

async fn upcoming_deliverables(
    pool: &PgPool,
    viewer: &CurrentUser,
    dates: Dates,
) -> Result<Vec<UpcomingLine>, AppError> {
    let records: Vec<UpcomingRecord> = sqlx::query_as(
        "select d.title, d.jira_key, u.name as owner, d.committed_date, d.internal_date,
            committed_original(d.id) as original_committed
         from deliverables d left join users u on u.id = d.owner_id
         where d.status in ('todo', 'in_progress', 'in_review')
           and d.committed_date is not null
           and ($1::bigint is null or d.owner_id = $1)
         order by d.committed_date, d.id
         limit $2",
    )
    .bind(visible_owner(viewer))
    .bind(UPCOMING_LIMIT)
    .fetch_all(pool)
    .await?;
    Ok(records
        .into_iter()
        .map(|record| UpcomingLine {
            when: dates.day(record.committed_date),
            internal: record.internal_date.map(|date| dates.day(date)),
            original: record
                .original_committed
                .filter(|original| *original != record.committed_date)
                .map(|original| dates.day(original)),
            owner: record
                .owner
                .unwrap_or_else(|| "Sin responsable".to_string()),
            title: record.title,
            key: record.jira_key,
        })
        .collect())
}

async fn due_soon(pool: &PgPool) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar(
        "select count(*) from deliverables
         where status in ('todo', 'in_progress', 'in_review')
           and committed_date between current_date and current_date + $1::int",
    )
    .bind(DUE_SOON_DAYS)
    .fetch_one(pool)
    .await?)
}

fn stat(value: impl ToString, label: &'static str, href: Option<&str>) -> Stat {
    Stat {
        value: value.to_string(),
        label,
        href: href.map(str::to_string),
    }
}

async fn month_absences(
    pool: &PgPool,
    viewer: &CurrentUser,
    month: &Month,
) -> Result<Vec<MonthAbsence>, AppError> {
    Ok(sqlx::query_as(
        "select u.name as person, t.name as type_name, a.unit, a.start_date, a.end_date,
            a.hours::float8 as hours, a.status
         from absences a
         join users u on u.id = a.user_id
         join absence_types t on t.id = a.absence_type_id
         where u.active
           and a.start_date <= $2 and a.end_date >= $1
           and (a.status = 'approved'
                or (a.status = 'pending' and ($3 in ('tl', 'manager') or a.user_id = $4)))
         order by a.start_date, u.name, a.id",
    )
    .bind(month.first)
    .bind(month.last)
    .bind(viewer.role.as_str())
    .bind(viewer.id)
    .fetch_all(pool)
    .await?)
}

async fn vacation_left(pool: &PgPool, user: i64, today: Date) -> Result<Option<f64>, AppError> {
    Ok(sqlx::query_scalar(
        "select (q.amount - absence_usage(
                    $1, t.id, 'approved', q.period_start,
                    (q.period_start + interval '1 year' - interval '1 day')::date
                ))::float8
         from absence_types t
         join absence_quotas q on q.absence_type_id = t.id and q.user_id = $1
            and q.period_start = date_trunc('year', $2::date)::date
         where t.code = 'vacation'",
    )
    .bind(user)
    .bind(today)
    .fetch_optional(pool)
    .await?)
}

async fn own_pending(pool: &PgPool, user: i64) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar(
        "select count(*) from absences where user_id = $1 and status = 'pending'",
    )
    .bind(user)
    .fetch_one(pool)
    .await?)
}

async fn planner(
    pool: &PgPool,
    user: &CurrentUser,
    query: &HomeQuery,
) -> Result<(Planner, Vec<MonthAbsence>, usize), AppError> {
    let today = calendar::today(pool).await?;
    let month = Month::from_query(query.month.as_deref(), today)?;
    let holiday_days: Vec<(Date, String)> = sqlx::query_as(
        "select h.day, h.name from holidays h
         join users u on u.country_code = h.country_code
         where u.id = $1 and h.day between $2 and $3
         order by h.day",
    )
    .bind(user.id)
    .bind(month.first)
    .bind(month.last)
    .fetch_all(pool)
    .await?;
    let absences = month_absences(pool, user, &month).await?;
    let deliverables = month_deliverables(pool, user, &month).await?;
    let days = month.layout(today, |day| {
        let holidays = holiday_days
            .iter()
            .filter(|(date, _)| *date == day)
            .map(|(_, name)| Mark::new("is-neutral", name.clone()));
        let people = absences
            .iter()
            .filter(|absence| {
                absence.start_date <= day && absence.end_date >= day && !calendar::is_weekend(day)
            })
            .map(|absence| {
                let short = calendar::short_name(&absence.person);
                let tone = if absence.status == "pending" {
                    "is-amber"
                } else {
                    "is-teal"
                };
                match (absence.unit.as_str(), absence.hours) {
                    ("hour", Some(hours)) => {
                        let hours = absences::round2(hours);
                        Mark {
                            tone,
                            text: format!("{short} · {hours} h"),
                            title: format!(
                                "{} · {} · {hours} h",
                                absence.person, absence.type_name
                            ),
                        }
                    }
                    _ => Mark {
                        tone,
                        text: short,
                        title: format!("{} · {}", absence.person, absence.type_name),
                    },
                }
            });
        holidays
            .chain(deliverable_marks(&deliverables, day))
            .chain(people)
            .collect()
    });
    let planner = Planner {
        month,
        days,
        week: absences::week_absences(pool, user).await?,
        upcoming: upcoming_deliverables(pool, user, Dates::new(today)).await?,
        stats: Vec::new(),
    };
    Ok((planner, absences, holiday_days.len()))
}

pub async fn home(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<HomeQuery>,
) -> Result<Response, AppError> {
    let pool = &state.pool;
    let (mut planner, absences, holidays_in_month) = planner(pool, &user, &query).await?;
    let approved = absences
        .iter()
        .filter(|absence| absence.status == "approved")
        .count();
    let nav = user.nav();
    Ok(match user.role {
        Role::Tl => {
            let unreviewed_month = holidays::unreviewed_month(pool).await?;
            let current = calendar::month_key(calendar::today(pool).await?);
            let review_href = format!("/holidays?month={current}");
            planner.stats = vec![
                stat(
                    absences::pending_count(pool).await?,
                    "por aprobar",
                    Some("/absences/inbox"),
                ),
                stat(
                    deliverables::pending_requests(pool).await?,
                    "cambios de fecha por aprobar",
                    Some("/date-requests"),
                ),
                stat(due_soon(pool).await?, "vencen en 14 días", None),
                stat(approved, "aprobadas en el mes", None),
                stat(holidays_in_month, "festivos del mes", None),
                stat(
                    if unreviewed_month.is_some() {
                        "Sin revisar"
                    } else {
                        "Revisado"
                    },
                    "festivos de este mes",
                    Some(&review_href),
                ),
            ];
            let jira_status = if state.jira.is_some() {
                if jira::sync_ready(&state).await?
                    && jira::sync_is_stale(pool, state.config.jira_sync_interval_minutes).await?
                {
                    jira::spawn_sync(state.clone(), Trigger::Login);
                }
                Some(jira::sync_status(&state).await?)
            } else {
                None
            };
            TlHome {
                nav,
                planner,
                unreviewed_month,
                jira_status,
            }
            .into_response()
        }
        Role::Manager => {
            planner.stats = vec![
                stat(approved, "aprobadas en el mes", None),
                stat(holidays_in_month, "festivos del mes", None),
            ];
            ManagerHome { nav, planner }.into_response()
        }
        Role::Dev => {
            let today = calendar::today(pool).await?;
            if let Some(left) = vacation_left(pool, user.id, today).await? {
                planner.stats.push(stat(
                    absences::round2(left),
                    "días de vacaciones disponibles",
                    None,
                ));
            }
            planner.stats.push(stat(
                own_pending(pool, user.id).await?,
                "solicitudes pendientes",
                Some("/absences"),
            ));
            planner
                .stats
                .push(stat(holidays_in_month, "festivos del mes", None));
            DevHome { nav, planner }.into_response()
        }
    })
}
