use sqlx::{FromRow, PgPool};
use time::{Date, Month as CalendarMonth};

use crate::error::AppError;

macro_rules! base {
    () => {
        "with base as (
    select d.id, d.owner_id, d.delivered_on, d.committed_date, d.internal_date, d.estimate_days,
        coalesce(committed_original(d.id), d.committed_date) as original_committed
    from deliverables d
    where d.status <> 'cancelled'
      and d.committed_date is not null
      and coalesce(d.delivered_on, d.committed_date) between $1 and $2
      and (d.delivered_on is not null or d.committed_date < $3)
      and ($4::bigint is null or d.owner_id = $4)
)"
    };
}

pub const ATTRIBUTABLE: [&str; 2] = ["estimation", "bug"];

pub fn shift_month(first: Date, months: i32) -> Date {
    let index = first.year() * 12 + i32::from(u8::from(first.month())) - 1 + months;
    let month = CalendarMonth::try_from((index.rem_euclid(12) + 1) as u8).unwrap_or(first.month());
    Date::from_calendar_date(index.div_euclid(12), month, 1).unwrap_or(first)
}

pub fn month_end(first: Date) -> Date {
    shift_month(first, 1) - time::Duration::days(1)
}

#[derive(Debug, FromRow)]
pub struct Summary {
    pub due: i64,
    pub delivered: i64,
    pub on_time_committed: i64,
    pub with_internal: i64,
    pub on_time_internal: i64,
    pub absorbed: i64,
    pub avg_deviation_days: Option<f64>,
    pub avg_internal_deviation_days: Option<f64>,
    pub avg_slack_consumption: Option<f64>,
}

#[derive(Debug, FromRow)]
pub struct MonthCompliance {
    pub month: Date,
    pub due: i64,
    pub on_time_committed: i64,
    pub with_internal: i64,
    pub on_time_internal: i64,
}

#[derive(Debug, FromRow)]
pub struct PersonRow {
    pub id: i64,
    pub name: String,
    pub specialty: Option<String>,
    pub with_internal: i64,
    pub on_time_internal: i64,
    pub avg_deviation_days: Option<f64>,
    pub delivered_estimate_days: f64,
    pub available_days: f64,
    pub absence_days: f64,
}

#[derive(Debug, FromRow)]
pub struct Attribution {
    pub owner_id: i64,
    pub attributable: i64,
    pub not_attributable: i64,
}

#[derive(Debug, FromRow)]
pub struct MonthPerformance {
    pub month_start: Date,
    pub delivered_estimate_days: f64,
    pub available_days: f64,
}

#[derive(Debug, FromRow)]
pub struct MonthCapacity {
    pub month_start: Date,
    pub workable_days: f64,
    pub absence_days: f64,
    pub milestones_due: i64,
}

pub fn ratio(part: i64, whole: i64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

impl MonthPerformance {
    pub fn performance(&self) -> Option<f64> {
        (self.available_days > 0.0).then(|| self.delivered_estimate_days / self.available_days)
    }
}

impl PersonRow {
    pub fn performance(&self) -> Option<f64> {
        (self.available_days > 0.0).then(|| self.delivered_estimate_days / self.available_days)
    }
}

pub async fn summary(
    pool: &PgPool,
    from: Date,
    to: Date,
    today: Date,
    owner: Option<i64>,
) -> Result<Summary, AppError> {
    Ok(sqlx::query_as(concat!(
        base!(),
        "
         select count(*) as due,
            count(*) filter (where delivered_on is not null) as delivered,
            count(*) filter (where delivered_on <= committed_date) as on_time_committed,
            count(*) filter (where internal_date is not null) as with_internal,
            count(*) filter (where delivered_on <= internal_date) as on_time_internal,
            count(*) filter (where delivered_on > internal_date and delivered_on <= committed_date) as absorbed,
            (avg(delivered_on - original_committed))::float8 as avg_deviation_days,
            (avg(delivered_on - internal_date))::float8 as avg_internal_deviation_days,
            (avg((delivered_on - internal_date)::float8 / (committed_date - internal_date))
                filter (where delivered_on is not null and committed_date > internal_date))::float8
                as avg_slack_consumption
         from base"
    ))
    .bind(from)
    .bind(to)
    .bind(today)
    .bind(owner)
    .fetch_one(pool)
    .await?)
}

pub async fn compliance_series(
    pool: &PgPool,
    from: Date,
    to: Date,
    today: Date,
    owner: Option<i64>,
) -> Result<Vec<MonthCompliance>, AppError> {
    Ok(sqlx::query_as(concat!(
        base!(),
        "
         select date_trunc('month', coalesce(delivered_on, committed_date))::date as month,
            count(*) as due,
            count(*) filter (where delivered_on <= committed_date) as on_time_committed,
            count(*) filter (where internal_date is not null) as with_internal,
            count(*) filter (where delivered_on <= internal_date) as on_time_internal
         from base group by 1 order by 1"
    ))
    .bind(from)
    .bind(to)
    .bind(today)
    .bind(owner)
    .fetch_all(pool)
    .await?)
}

pub async fn change_reasons(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<Vec<(String, i64)>, AppError> {
    Ok(sqlx::query_as(
        "select dc.reason_category, count(*)::bigint
         from date_changes dc
         where dc.field = 'committed' and dc.reason_category <> 'initial'
           and dc.changed_at::date between $1 and $2
         group by 1",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?)
}

pub async fn people(
    pool: &PgPool,
    from: Date,
    to: Date,
    today: Date,
) -> Result<Vec<PersonRow>, AppError> {
    Ok(sqlx::query_as(concat!(
        base!(),
        "
         select u.id, u.name, u.specialty,
            (select count(*) from base b where b.owner_id = u.id and b.internal_date is not null) as with_internal,
            (select count(*) from base b where b.owner_id = u.id and b.delivered_on <= b.internal_date) as on_time_internal,
            (select avg(b.delivered_on - b.original_committed) from base b where b.owner_id = u.id)::float8 as avg_deviation_days,
            (select coalesce(sum(d.estimate_days), 0) from deliverables d
              where d.owner_id = u.id and d.delivered_on between $1 and $2)::float8 as delivered_estimate_days,
            (business_days($1, least($2, $3), u.country_code)
                - absence_days(u.id, $1, least($2, $3)))::float8 as available_days,
            absence_days(u.id, $1, $2)::float8 as absence_days
         from users u
         where u.role = 'dev' and u.active
         order by u.name"
    ))
    .bind(from)
    .bind(to)
    .bind(today)
    .bind(None::<i64>)
    .fetch_all(pool)
    .await?)
}

pub async fn attribution(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<Vec<Attribution>, AppError> {
    Ok(sqlx::query_as(
        "select d.owner_id,
            count(*) filter (where dc.reason_category in ('estimation', 'bug')) as attributable,
            count(*) filter (where dc.reason_category not in ('estimation', 'bug')) as not_attributable
         from date_changes dc join deliverables d on d.id = dc.deliverable_id
         where dc.field = 'committed' and dc.reason_category <> 'initial'
           and dc.changed_at::date between $1 and $2 and d.owner_id is not null
         group by d.owner_id",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?)
}

pub async fn performance_series(
    pool: &PgPool,
    last_month: Date,
    today: Date,
    person: Option<i64>,
) -> Result<Vec<MonthPerformance>, AppError> {
    Ok(sqlx::query_as(
        "with bounds as (
            select m::date as month_start,
                (m + interval '1 month - 1 day')::date as month_end,
                least((m + interval '1 month - 1 day')::date, $2::date) as capped_end
            from generate_series($1::date - interval '5 months', $1::date, interval '1 month') as m
         )
         select b.month_start,
            coalesce(sum((select coalesce(sum(d.estimate_days), 0) from deliverables d
                where d.owner_id = u.id and d.delivered_on between b.month_start and b.month_end)), 0)::float8
                as delivered_estimate_days,
            coalesce(sum(business_days(b.month_start, b.capped_end, u.country_code)
                - absence_days(u.id, b.month_start, b.capped_end)), 0)::float8 as available_days
         from bounds b
         cross join users u
         where u.role = 'dev' and u.active and ($3::bigint is null or u.id = $3)
         group by b.month_start
         order by b.month_start",
    )
    .bind(last_month)
    .bind(today)
    .bind(person)
    .fetch_all(pool)
    .await?)
}

pub async fn capacity(
    pool: &PgPool,
    first_month: Date,
    last_month: Date,
) -> Result<Vec<MonthCapacity>, AppError> {
    Ok(sqlx::query_as(
        "with bounds as (
            select m::date as month_start, (m + interval '1 month - 1 day')::date as month_end
            from generate_series($1::date, $2::date, interval '1 month') as m
         )
         select b.month_start,
            team_business_days(b.month_start, b.month_end)::float8 as workable_days,
            (select coalesce(sum(absence_days(u.id, b.month_start, b.month_end)), 0)
               from users u where u.role = 'dev' and u.active)::float8 as absence_days,
            (select count(*) from milestones ms
              where ms.dev_end_date between b.month_start and b.month_end
                and ms.progress <> 'external') as milestones_due
         from bounds b
         order by b.month_start",
    )
    .bind(first_month)
    .bind(last_month)
    .fetch_all(pool)
    .await?)
}

pub async fn active_developers(pool: &PgPool) -> Result<i64, AppError> {
    Ok(
        sqlx::query_scalar("select count(*) from users where role = 'dev' and active")
            .fetch_one(pool)
            .await?,
    )
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn months_shift_across_year_boundaries() {
        assert_eq!(shift_month(date!(2026 - 12 - 01), 1), date!(2027 - 01 - 01));
        assert_eq!(
            shift_month(date!(2027 - 01 - 01), -2),
            date!(2026 - 11 - 01)
        );
        assert_eq!(
            shift_month(date!(2026 - 12 - 01), -5),
            date!(2026 - 07 - 01)
        );
        assert_eq!(
            shift_month(date!(2026 - 03 - 01), -14),
            date!(2025 - 01 - 01)
        );
    }

    #[test]
    fn a_month_ends_on_its_last_day() {
        assert_eq!(month_end(date!(2027 - 02 - 01)), date!(2027 - 02 - 28));
        assert_eq!(month_end(date!(2028 - 02 - 01)), date!(2028 - 02 - 29));
        assert_eq!(month_end(date!(2026 - 12 - 01)), date!(2026 - 12 - 31));
    }

    #[test]
    fn ratios_are_missing_without_a_denominator() {
        assert_eq!(ratio(1, 0), None);
        assert_eq!(ratio(1, 4), Some(0.25));
    }
}
