use std::collections::HashMap;

use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sqlx::PgPool;
use time::Date;

use crate::absences::{self, BalanceRow};
use crate::auth::{AnyRole, Auth, CurrentUser, Nav, Role, TlOrManager};
use crate::calendar::{self, Month};
use crate::charts::{
    self, BarChart, BarSpec, ColumnSpec, LineChart, LineSeries, LineSpec, StackedChart, TrackBar,
};
use crate::deliverables::ReasonCategory;
use crate::error::AppError;
use crate::metrics::{self, ATTRIBUTABLE, Attribution, MonthPerformance, PersonRow, Summary};
use crate::roadmap::{self, Upcoming};
use crate::state::AppState;

const SERIES_MONTHS: i32 = 5;
const CAPACITY_BEFORE: i32 = 3;
const CAPACITY_AFTER: i32 = 2;
const PERFORMANCE_SCALE: f64 = 1.5;
const PERCENT_STEP_COUNT: f64 = 3.0;

pub struct MonthNav {
    title: String,
    prev_href: String,
    next_href: String,
}

pub struct Delta {
    text: String,
    tone: &'static str,
    up: bool,
    versus: String,
}

pub struct Kpi {
    label: &'static str,
    value: String,
    detail: String,
    delta: Option<Delta>,
}

pub struct PersonView {
    name: String,
    specialty: Option<String>,
    on_time: String,
    deviation: String,
    performance: String,
    track: Option<TrackBar>,
    attributable: i64,
    absences: String,
    href: String,
    selected: bool,
}

pub struct Fact {
    value: String,
    label: String,
}

pub struct PersonDetail {
    name: String,
    sub: String,
    chart: LineChart,
    facts: Vec<Fact>,
}

#[derive(Template, WebTemplate)]
#[template(path = "dashboard/team.html")]
pub struct TeamPage {
    nav: Option<Nav>,
    month: MonthNav,
    subtitle: String,
    kpis: Vec<Kpi>,
    compliance: LineChart,
    upcoming: Vec<Upcoming>,
    reasons: BarChart,
    reasons_title: String,
    capacity: StackedChart,
    people: Vec<PersonView>,
    team_average: String,
    detail: Option<PersonDetail>,
}

#[derive(Template, WebTemplate)]
#[template(path = "dashboard/me.html")]
pub struct DevPage {
    nav: Option<Nav>,
    month: MonthNav,
    subtitle: String,
    kpis: Vec<Kpi>,
    performance: LineChart,
    balances: Vec<BalanceRow>,
    balances_title: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "dashboard/_person.html")]
pub struct PersonPartial {
    detail: PersonDetail,
}

#[derive(Deserialize)]
pub struct MonthQuery {
    month: Option<String>,
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn short_month(date: Date) -> String {
    capitalized(&calendar::month_name(date)[..3])
}

fn plural(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn percent(ratio: Option<f64>) -> Option<i64> {
    ratio.map(|value| (value * 100.0).round() as i64)
}

fn percent_text(ratio: Option<f64>) -> String {
    percent(ratio).map_or("Sin datos".to_string(), |value| format!("{value} %"))
}

fn month_nav(month: &Month) -> MonthNav {
    MonthNav {
        title: month.title.clone(),
        prev_href: format!("/dashboard?month={}", month.prev),
        next_href: format!("/dashboard?month={}", month.next),
    }
}

fn previous_of(month: &Month) -> Result<Month, AppError> {
    Month::of(metrics::shift_month(month.first, -1))
}

fn points_delta(current: Option<f64>, previous: Option<f64>, versus: &str) -> Option<Delta> {
    let diff = percent(current)? - percent(previous)?;
    Some(Delta {
        text: if diff == 0 {
            "sin cambio".to_string()
        } else {
            format!("{} pts", charts::signed(diff as f64, 0))
        },
        tone: match diff {
            0 => "flat",
            1.. => "good",
            _ => "bad",
        },
        up: diff > 0,
        versus: versus.to_string(),
    })
}

fn days_delta(current: Option<f64>, previous: Option<f64>, versus: &str) -> Option<Delta> {
    let diff = charts::round1(current? - previous?);
    Some(Delta {
        text: if diff == 0.0 {
            "sin cambio".to_string()
        } else {
            format!("{} días", charts::signed(diff, 1))
        },
        tone: if diff == 0.0 {
            "flat"
        } else if diff < 0.0 {
            "good"
        } else {
            "bad"
        },
        up: diff > 0.0,
        versus: versus.to_string(),
    })
}

fn days_value(value: Option<f64>) -> String {
    value.map_or("Sin datos".to_string(), |days| {
        format!("{} días", charts::signed(days, 1))
    })
}

fn fraction(part: i64, whole: i64) -> String {
    format!("{part} de {whole}")
}

struct Months {
    labels: Vec<String>,
    tips: Vec<String>,
    firsts: Vec<Date>,
}

fn months_ending_at(last: Date) -> Result<Months, AppError> {
    let firsts: Vec<Date> = (-SERIES_MONTHS..=0)
        .map(|offset| metrics::shift_month(last, offset))
        .collect();
    let tips = firsts
        .iter()
        .map(|first| Month::of(*first).map(|month| month.title))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Months {
        labels: firsts.iter().map(|first| short_month(*first)).collect(),
        tips,
        firsts,
    })
}

fn team_kpis(
    current: &Summary,
    previous: &Summary,
    reasons: &HashMap<String, i64>,
    month: &Month,
    versus: &str,
) -> Vec<Kpi> {
    let month_text = calendar::month_name(month.first);
    let committed = metrics::ratio(current.on_time_committed, current.due);
    let internal = metrics::ratio(current.on_time_internal, current.with_internal);
    let total: i64 = reasons.values().sum();
    let attributable: i64 = ATTRIBUTABLE
        .iter()
        .map(|reason| reasons.get(*reason).copied().unwrap_or(0))
        .sum();
    let nothing_due = format!("Sin entregables con vencimiento en {month_text}");
    vec![
        Kpi {
            label: "Entregado en la fecha comprometida",
            value: percent_text(committed),
            detail: if current.due == 0 {
                nothing_due.clone()
            } else {
                format!(
                    "{} entregables",
                    fraction(current.on_time_committed, current.due)
                )
            },
            delta: points_delta(
                committed,
                metrics::ratio(previous.on_time_committed, previous.due),
                versus,
            ),
        },
        Kpi {
            label: "Entregado en la fecha interna",
            value: percent_text(internal),
            detail: if current.with_internal == 0 {
                nothing_due
            } else if current.absorbed > 0 {
                format!(
                    "{} · la holgura absorbió {}",
                    fraction(current.on_time_internal, current.with_internal),
                    plural(current.absorbed, "entrega", "entregas")
                )
            } else {
                fraction(current.on_time_internal, current.with_internal)
            },
            delta: points_delta(
                internal,
                metrics::ratio(previous.on_time_internal, previous.with_internal),
                versus,
            ),
        },
        Kpi {
            label: "Desvío promedio",
            value: days_value(current.avg_deviation_days),
            detail: "contra la fecha comprometida original".to_string(),
            delta: days_delta(
                current.avg_deviation_days,
                previous.avg_deviation_days,
                versus,
            ),
        },
        Kpi {
            label: "Cambios de fecha",
            value: total.to_string(),
            detail: if total == 0 {
                "Ninguna fecha comprometida cambió".to_string()
            } else {
                format!(
                    "{} atribuible{} al equipo · {} por alcance, dependencias o ausencias",
                    attributable,
                    if attributable == 1 { "" } else { "s" },
                    total - attributable
                )
            },
            delta: None,
        },
    ]
}

fn compliance_chart(months: &Months, rows: &[metrics::MonthCompliance]) -> LineChart {
    let by_month: HashMap<Date, &metrics::MonthCompliance> =
        rows.iter().map(|row| (row.month, row)).collect();
    let value = |first: &Date, pick: fn(&metrics::MonthCompliance) -> Option<f64>| {
        by_month
            .get(first)
            .and_then(|row| pick(row))
            .map(|ratio| (ratio * 100.0).round())
    };
    let committed = |row: &metrics::MonthCompliance| metrics::ratio(row.on_time_committed, row.due);
    let internal =
        |row: &metrics::MonthCompliance| metrics::ratio(row.on_time_internal, row.with_internal);
    charts::line_chart(LineSpec {
        title: "Cumplimiento por mes".to_string(),
        labels: months.labels.clone(),
        tips: months.tips.clone(),
        series: vec![
            LineSeries {
                name: "Comprometida".to_string(),
                class: "s1",
                values: months
                    .firsts
                    .iter()
                    .map(|first| value(first, committed))
                    .collect(),
                dashed: false,
            },
            LineSeries {
                name: "Interna".to_string(),
                class: "s2",
                values: months
                    .firsts
                    .iter()
                    .map(|first| value(first, internal))
                    .collect(),
                dashed: false,
            },
        ],
        max: 100.0,
        step: 25.0,
        unit: " %",
        places: 0,
        end_labels: true,
        width: 760.0,
        height: 270.0,
    })
}

fn reasons_chart(reasons: &HashMap<String, i64>) -> BarChart {
    let specs = ReasonCategory::ALL
        .into_iter()
        .map(|category| {
            let count = reasons.get(category.as_str()).copied().unwrap_or(0);
            let attributable = ATTRIBUTABLE.contains(&category.as_str());
            let verdict = if attributable {
                "atribuible al equipo"
            } else {
                "no atribuible"
            };
            BarSpec {
                label: category.label().to_string(),
                value: count as f64,
                class: if attributable { "s2" } else { "s1" },
                value_note: match (count, attributable) {
                    (0, _) => "0".to_string(),
                    (_, true) => format!("{count} · atribuible"),
                    _ => count.to_string(),
                },
                tip: format!("{} · {verdict}", plural(count, "cambio", "cambios")),
                cells: vec![
                    category.label().to_string(),
                    count.to_string(),
                    if attributable { "Sí" } else { "No" }.to_string(),
                ],
            }
        })
        .collect();
    charts::bar_chart(
        "Cambios de fecha comprometida por motivo",
        specs,
        "{}",
        vec![
            "Motivo".to_string(),
            "Cambios".to_string(),
            "Atribuible".to_string(),
        ],
    )
}

fn weekdays_in(first: Date) -> f64 {
    let month = Month::of(first).map(|month| month.days().collect::<Vec<_>>());
    month
        .unwrap_or_default()
        .into_iter()
        .filter(|day| !calendar::is_weekend(*day))
        .count() as f64
}

fn capacity_chart(
    rows: &[metrics::MonthCapacity],
    developers: i64,
) -> Result<StackedChart, AppError> {
    let specs = rows
        .iter()
        .map(|row| {
            let total = weekdays_in(row.month_start) * developers as f64;
            let available = (row.workable_days - row.absence_days).max(0.0);
            let away = (total - available).max(0.0);
            let milestones = row.milestones_due;
            Ok(ColumnSpec {
                label: short_month(row.month_start),
                tip_title: Month::of(row.month_start)?.title,
                base: available,
                top: away,
                note: (milestones > 0).then(|| plural(milestones, "hito", "hitos")),
                tip: format!(
                    "s1 Disponibles: {} días\ns2 Ausencias y festivos: {} días\nnone Hitos que vencen: {milestones}",
                    charts::amount(available),
                    charts::amount(away)
                ),
                cells: vec![
                    short_month(row.month_start),
                    charts::amount(available),
                    charts::amount(away),
                    milestones.to_string(),
                ],
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(charts::stacked_chart(
        "Capacidad del equipo por mes",
        specs,
        vec![
            "Mes".to_string(),
            "Disponibles".to_string(),
            "Ausencias y festivos".to_string(),
            "Hitos".to_string(),
        ],
    ))
}

fn performance_values(series: &[MonthPerformance], months: &Months) -> Vec<Option<f64>> {
    months
        .firsts
        .iter()
        .map(|first| {
            series
                .iter()
                .find(|row| row.month_start == *first)
                .and_then(MonthPerformance::performance)
                .map(|ratio| (ratio * 100.0).round())
        })
        .collect()
}

fn performance_chart(title: &str, months: &Months, series: Vec<LineSeries>) -> LineChart {
    let peak = series
        .iter()
        .flat_map(|line| line.values.iter().flatten().copied())
        .fold(100.0, f64::max);
    let (max, step) = charts::nice_scale(peak, PERCENT_STEP_COUNT);
    charts::line_chart(LineSpec {
        title: title.to_string(),
        labels: months.labels.clone(),
        tips: months.tips.clone(),
        series,
        max,
        step,
        unit: " %",
        places: 0,
        end_labels: false,
        width: 520.0,
        height: 220.0,
    })
}

fn average(values: &[Option<f64>]) -> Option<f64> {
    let known: Vec<f64> = values.iter().flatten().copied().collect();
    (!known.is_empty()).then(|| (known.iter().sum::<f64>() / known.len() as f64).round())
}

fn team_average(people: &[PersonRow]) -> Option<f64> {
    let delivered: f64 = people.iter().map(|row| row.delivered_estimate_days).sum();
    let available: f64 = people.iter().map(|row| row.available_days).sum();
    (available > 0.0).then(|| delivered / available)
}

fn person_views(
    people: &[PersonRow],
    attribution: &[Attribution],
    month: &Month,
    selected: Option<i64>,
) -> Vec<PersonView> {
    let average = team_average(people);
    let scale = people
        .iter()
        .filter_map(PersonRow::performance)
        .fold(PERFORMANCE_SCALE, f64::max);
    people
        .iter()
        .map(|row| {
            let performance = row.performance();
            PersonView {
                name: row.name.clone(),
                specialty: row.specialty.clone(),
                on_time: if row.with_internal == 0 {
                    "Sin datos".to_string()
                } else {
                    fraction(row.on_time_internal, row.with_internal)
                },
                deviation: row
                    .avg_deviation_days
                    .map_or("Sin datos".to_string(), |days| {
                        format!("{} d", charts::signed(days, 1))
                    }),
                performance: percent_text(performance),
                track: performance.map(|value| charts::track(value, average, scale)),
                attributable: attribution
                    .iter()
                    .find(|item| item.owner_id == row.id)
                    .map_or(0, |item| item.attributable),
                absences: format!("{} d", charts::amount(row.absence_days)),
                href: format!("/dashboard/people/{}?month={}", row.id, month.key),
                selected: selected == Some(row.id),
            }
        })
        .collect()
}

async fn person_detail(
    pool: &PgPool,
    month: &Month,
    today: Date,
    people: &[PersonRow],
    attribution: &[Attribution],
    id: i64,
) -> Result<PersonDetail, AppError> {
    let row = people
        .iter()
        .find(|row| row.id == id)
        .ok_or(AppError::NotFound)?;
    let months = months_ending_at(month.first)?;
    let own = metrics::performance_series(pool, month.first, today, Some(id)).await?;
    let team = metrics::performance_series(pool, month.first, today, None).await?;
    let chart = performance_chart(
        "Rendimiento mensual de la persona contra el equipo",
        &months,
        vec![
            LineSeries {
                name: "Persona".to_string(),
                class: "s1",
                values: performance_values(&own, &months),
                dashed: false,
            },
            LineSeries {
                name: "Equipo".to_string(),
                class: "ctx",
                values: performance_values(&team, &months),
                dashed: true,
            },
        ],
    );
    let attributable = attribution
        .iter()
        .find(|item| item.owner_id == id)
        .map_or(0, |item| item.attributable);
    let mut sub = format!(
        "rendimiento mensual de {} a {}",
        calendar::month_name(months.firsts[0]),
        calendar::month_name(month.first)
    );
    if let Some(specialty) = &row.specialty {
        sub = format!("{specialty} · {sub}");
    } else {
        sub = capitalized(&sub);
    }
    Ok(PersonDetail {
        name: row.name.clone(),
        sub,
        chart,
        facts: vec![
            Fact {
                value: percent_text(row.performance()),
                label: format!(
                    "rendimiento de {} (equipo {})",
                    calendar::month_name(month.first),
                    percent_text(team_average(people))
                ),
            },
            Fact {
                value: attributable.to_string(),
                label: "cambios de fecha atribuibles".to_string(),
            },
            Fact {
                value: if row.with_internal == 0 {
                    "Sin datos".to_string()
                } else {
                    fraction(row.on_time_internal, row.with_internal)
                },
                label: "entregas en la fecha interna".to_string(),
            },
            Fact {
                value: format!("{} d", charts::amount(row.absence_days)),
                label: "de ausencias en el mes".to_string(),
            },
        ],
    })
}

async fn team_page(
    state: &AppState,
    user: &CurrentUser,
    month: Month,
    today: Date,
) -> Result<TeamPage, AppError> {
    let pool = &state.pool;
    let previous = previous_of(&month)?;
    let versus = format!("vs {}", calendar::month_name(previous.first));
    let months = months_ending_at(month.first)?;
    let first_of_series = months.firsts[0];
    let current = metrics::summary(pool, month.first, month.last, today, None).await?;
    let before = metrics::summary(pool, previous.first, previous.last, today, None).await?;
    let reasons: HashMap<String, i64> = metrics::change_reasons(pool, month.first, month.last)
        .await?
        .into_iter()
        .collect();
    let series = metrics::compliance_series(pool, first_of_series, month.last, today, None).await?;
    let capacity = metrics::capacity(
        pool,
        metrics::shift_month(month.first, -CAPACITY_BEFORE),
        metrics::shift_month(month.first, CAPACITY_AFTER),
    )
    .await?;
    let developers = metrics::active_developers(pool).await?;
    let people = metrics::people(pool, month.first, month.last, today).await?;
    let attribution = metrics::attribution(pool, month.first, month.last).await?;
    let first_person = people.first().map(|row| row.id);
    let detail = match first_person {
        Some(id) => Some(person_detail(pool, &month, today, &people, &attribution, id).await?),
        None => None,
    };
    Ok(TeamPage {
        nav: user.nav(),
        month: month_nav(&month),
        subtitle: format!(
            "{} · {}",
            plural(developers, "desarrollador", "desarrolladores"),
            month.label
        ),
        kpis: team_kpis(&current, &before, &reasons, &month, &versus),
        compliance: compliance_chart(&months, &series),
        upcoming: roadmap::upcoming(pool, today).await?,
        reasons: reasons_chart(&reasons),
        reasons_title: format!(
            "Cambios de fecha comprometida de {}, por motivo",
            calendar::month_name(month.first)
        ),
        capacity: capacity_chart(&capacity, developers)?,
        team_average: percent_text(team_average(&people)),
        people: person_views(&people, &attribution, &month, first_person),
        detail,
    })
}

async fn dev_page(
    state: &AppState,
    user: &CurrentUser,
    month: Month,
    today: Date,
) -> Result<DevPage, AppError> {
    let pool = &state.pool;
    let previous = previous_of(&month)?;
    let versus = format!("vs {}", calendar::month_name(previous.first));
    let months = months_ending_at(month.first)?;
    let current = metrics::summary(pool, month.first, month.last, today, Some(user.id)).await?;
    let before =
        metrics::summary(pool, previous.first, previous.last, today, Some(user.id)).await?;
    let series = metrics::performance_series(pool, month.first, today, Some(user.id)).await?;
    let values = performance_values(&series, &months);
    let mine = average(&values);
    let this_month = values.last().copied().flatten();
    let absent = metrics::people(pool, month.first, month.last, today)
        .await?
        .into_iter()
        .find(|row| row.id == user.id)
        .map_or(0.0, |row| row.absence_days);
    let internal = metrics::ratio(current.on_time_internal, current.with_internal);
    let nothing_due = format!(
        "Sin entregables con vencimiento en {}",
        calendar::month_name(month.first)
    );
    let kpis = vec![
        Kpi {
            label: "Entregado en la fecha interna",
            value: percent_text(internal),
            detail: if current.with_internal == 0 {
                nothing_due.clone()
            } else {
                format!(
                    "{} entregables",
                    fraction(current.on_time_internal, current.with_internal)
                )
            },
            delta: points_delta(
                internal,
                metrics::ratio(before.on_time_internal, before.with_internal),
                &versus,
            ),
        },
        Kpi {
            label: "Desvío contra la fecha interna",
            value: days_value(current.avg_internal_deviation_days),
            detail: if current.avg_internal_deviation_days.is_some() {
                "promedio en días; negativo es antes de la fecha".to_string()
            } else {
                nothing_due
            },
            delta: days_delta(
                current.avg_internal_deviation_days,
                before.avg_internal_deviation_days,
                &versus,
            ),
        },
        Kpi {
            label: "Rendimiento del mes",
            value: this_month.map_or("Sin datos".to_string(), |value| format!("{value} %")),
            detail: mine.map_or("Aún sin historial".to_string(), |value| {
                format!("tu promedio de 6 meses: {value} %")
            }),
            delta: None,
        },
        Kpi {
            label: "Ausencias del mes",
            value: format!("{} d", charts::amount(absent)),
            detail: "días hábiles aprobados".to_string(),
            delta: None,
        },
    ];
    let own = LineSeries {
        name: "Tú".to_string(),
        class: "s1",
        values: values.clone(),
        dashed: false,
    };
    let reference = LineSeries {
        name: "Tu promedio".to_string(),
        class: "ctx",
        values: values.iter().map(|_| mine).collect(),
        dashed: true,
    };
    Ok(DevPage {
        nav: user.nav(),
        month: month_nav(&month),
        subtitle: format!("Tu resumen · {}", month.label),
        kpis,
        performance: performance_chart("Tu rendimiento por mes", &months, vec![own, reference]),
        balances: absences::balances(pool, month.first, Some(user.id), false).await?,
        balances_title: format!("Cupos vigentes en {}", calendar::month_name(month.first)),
    })
}

pub async fn index(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<MonthQuery>,
) -> Result<Response, AppError> {
    let today = calendar::today(&state.pool).await?;
    let month = Month::from_query(query.month.as_deref(), today)?;
    if user.role == Role::Dev {
        Ok(dev_page(&state, &user, month, today).await?.into_response())
    } else {
        Ok(team_page(&state, &user, month, today)
            .await?
            .into_response())
    }
}

pub async fn person(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOrManager>,
    Path(id): Path<i64>,
    Query(query): Query<MonthQuery>,
) -> Result<PersonPartial, AppError> {
    let today = calendar::today(&state.pool).await?;
    let month = Month::from_query(query.month.as_deref(), today)?;
    let people = metrics::people(&state.pool, month.first, month.last, today).await?;
    let attribution = metrics::attribution(&state.pool, month.first, month.last).await?;
    Ok(PersonPartial {
        detail: person_detail(&state.pool, &month, today, &people, &attribution, id).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_deltas_are_signed_and_flat_when_equal() {
        let up = points_delta(Some(0.83), Some(0.8), "vs noviembre").unwrap();
        assert_eq!((up.text.as_str(), up.tone, up.up), ("+3 pts", "good", true));
        let down = points_delta(Some(0.5), Some(0.6), "vs noviembre").unwrap();
        assert_eq!((down.text.as_str(), down.tone), ("−10 pts", "bad"));
        let flat = points_delta(Some(0.5), Some(0.5), "vs noviembre").unwrap();
        assert_eq!((flat.text.as_str(), flat.tone), ("sin cambio", "flat"));
        assert!(points_delta(None, Some(0.5), "x").is_none());
    }

    #[test]
    fn a_lower_deviation_is_an_improvement() {
        let better = days_delta(Some(1.4), Some(2.0), "vs noviembre").unwrap();
        assert_eq!((better.text.as_str(), better.tone), ("−0,6 días", "good"));
        let worse = days_delta(Some(2.0), Some(1.0), "vs noviembre").unwrap();
        assert_eq!(
            (worse.text.as_str(), worse.tone, worse.up),
            ("+1,0 días", "bad", true)
        );
    }

    #[test]
    fn plurals_follow_the_count() {
        assert_eq!(plural(1, "hito", "hitos"), "1 hito");
        assert_eq!(plural(3, "hito", "hitos"), "3 hitos");
    }

    #[test]
    fn weekdays_exclude_weekends() {
        assert_eq!(weekdays_in(time::macros::date!(2027 - 01 - 01)), 21.0);
        assert_eq!(weekdays_in(time::macros::date!(2026 - 12 - 01)), 23.0);
    }

    #[test]
    fn an_average_ignores_missing_months() {
        assert_eq!(average(&[Some(90.0), None, Some(100.0)]), Some(95.0));
        assert_eq!(average(&[None, None]), None);
    }
}
