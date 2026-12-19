mod common;

use portal_equipo::metrics;
use sqlx::PgPool;
use time::Date;
use time::macros::date;

const JANUARY: Date = date!(2027 - 01 - 01);
const JANUARY_END: Date = date!(2027 - 01 - 31);
const TODAY: Date = date!(2027 - 01 - 25);

struct Fixture {
    a: i64,
    b: i64,
}

async fn fixture(pool: &PgPool) -> Fixture {
    let seeded = common::seed_users(pool).await;
    sqlx::raw_sql(include_str!("fixtures/metrics.sql"))
        .execute(pool)
        .await
        .unwrap();
    Fixture {
        a: seeded.dev_a,
        b: seeded.dev_b,
    }
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-3
}

#[sqlx::test(migrations = "./migrations")]
async fn business_and_absence_days_match_the_hand_calculation(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let business: i32 =
        sqlx::query_scalar("select business_days('2027-01-01', '2027-01-31', 'GT')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(business, 21);
    let absent: f64 =
        sqlx::query_scalar("select absence_days($1, '2027-01-01', '2027-01-31')::float8")
            .bind(fixture.a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(close(absent, 5.5));
    let partial: f64 =
        sqlx::query_scalar("select absence_days($1, '2027-01-06', '2027-01-31')::float8")
            .bind(fixture.a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(close(partial, 3.5));
    let none: f64 =
        sqlx::query_scalar("select absence_days($1, '2027-01-01', '2027-01-31')::float8")
            .bind(fixture.b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(close(none, 0.0));
}

#[sqlx::test(migrations = "./migrations")]
async fn absences_by_hours_count_as_a_share_of_the_eight_hour_day(pool: PgPool) {
    let fixture = fixture(&pool).await;
    sqlx::query(
        "insert into absence_types (code, name, unit, quota_period, measure) values ('perm_h', 'Permiso por horas', 'hour', 'month', 'hours')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours, start_time, end_time, status, decided_by, decided_at)
         select $1, t.id, 'hour', '2027-01-20', '2027-01-20', 2, '09:00', '11:00', 'approved', $1, now()
         from absence_types t where t.code = 'perm_h'",
    )
    .bind(fixture.b)
    .execute(&pool)
    .await
    .unwrap();
    let absent: f64 =
        sqlx::query_scalar("select absence_days($1, '2027-01-01', '2027-01-31')::float8")
            .bind(fixture.b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(close(absent, 0.25));
}

#[sqlx::test(migrations = "./migrations")]
async fn holidays_of_the_country_reduce_business_days_and_absence_days(pool: PgPool) {
    let fixture = fixture(&pool).await;
    sqlx::query("insert into holidays (country_code, day, name) values ('GT', '2027-01-06', 'Reyes'), ('GT', '2027-01-20', 'Local')")
        .execute(&pool)
        .await
        .unwrap();
    let business: i32 =
        sqlx::query_scalar("select business_days('2027-01-01', '2027-01-31', 'GT')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(business, 19);
    let absent: f64 =
        sqlx::query_scalar("select absence_days($1, '2027-01-01', '2027-01-31')::float8")
            .bind(fixture.a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(close(absent, 4.5));
    let capacity = metrics::capacity(&pool, JANUARY, JANUARY).await.unwrap();
    assert!(close(capacity[0].workable_days, 38.0));
    let people = metrics::people(&pool, JANUARY, JANUARY_END, TODAY)
        .await
        .unwrap();
    let b = people.iter().find(|row| row.id == fixture.b).unwrap();
    assert!(close(b.available_days, 15.0));
}

#[sqlx::test(migrations = "./migrations")]
async fn team_summary_matches_the_hand_calculation(pool: PgPool) {
    fixture(&pool).await;
    let summary = metrics::summary(&pool, JANUARY, JANUARY_END, TODAY, None)
        .await
        .unwrap();
    assert_eq!(summary.due, 3);
    assert_eq!(summary.delivered, 2);
    assert_eq!(summary.on_time_committed, 1);
    assert_eq!(summary.with_internal, 3);
    assert_eq!(summary.on_time_internal, 1);
    assert_eq!(summary.absorbed, 0);
    assert!(close(summary.avg_deviation_days.unwrap(), 2.0));
    assert!(close(summary.avg_slack_consumption.unwrap(), 1.0));
    assert!(close(summary.avg_internal_deviation_days.unwrap(), 5.0));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_person_summary_only_counts_their_own_deliverables(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let a = metrics::summary(&pool, JANUARY, JANUARY_END, TODAY, Some(fixture.a))
        .await
        .unwrap();
    assert_eq!((a.due, a.on_time_internal, a.with_internal), (1, 1, 1));
    assert!(close(a.avg_internal_deviation_days.unwrap(), 0.0));
    let b = metrics::summary(&pool, JANUARY, JANUARY_END, TODAY, Some(fixture.b))
        .await
        .unwrap();
    assert_eq!((b.due, b.on_time_internal, b.with_internal), (2, 0, 2));
}

#[sqlx::test(migrations = "./migrations")]
async fn open_deliverables_are_due_only_once_their_date_has_passed(pool: PgPool) {
    fixture(&pool).await;
    let before = metrics::summary(&pool, JANUARY, JANUARY_END, date!(2027 - 01 - 17), None)
        .await
        .unwrap();
    assert_eq!(before.due, 2);
    let none = metrics::summary(
        &pool,
        date!(2027 - 02 - 01),
        date!(2027 - 02 - 28),
        TODAY,
        None,
    )
    .await
    .unwrap();
    assert_eq!(none.due, 0);
    assert_eq!(none.avg_deviation_days, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn change_reasons_and_attribution_are_counted_for_the_month(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let reasons = metrics::change_reasons(&pool, JANUARY, JANUARY_END)
        .await
        .unwrap();
    assert_eq!(reasons, vec![("estimation".to_string(), 1)]);
    let other = metrics::change_reasons(&pool, date!(2027 - 02 - 01), date!(2027 - 02 - 28))
        .await
        .unwrap();
    assert!(other.is_empty());
    let attribution = metrics::attribution(&pool, JANUARY, JANUARY_END)
        .await
        .unwrap();
    assert_eq!(attribution.len(), 1);
    assert_eq!(attribution[0].owner_id, fixture.b);
    assert_eq!(attribution[0].attributable, 1);
    assert_eq!(attribution[0].not_attributable, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn people_rows_carry_compliance_deviation_and_performance(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let people = metrics::people(&pool, JANUARY, JANUARY_END, TODAY)
        .await
        .unwrap();
    assert_eq!(people.len(), 2);
    let a = people.iter().find(|row| row.id == fixture.a).unwrap();
    assert_eq!((a.with_internal, a.on_time_internal), (1, 1));
    assert!(close(a.avg_deviation_days.unwrap(), -3.0));
    assert!(close(a.available_days, 11.5));
    assert!(close(a.absence_days, 5.5));
    assert!(close(a.performance().unwrap(), 5.0 / 11.5));
    let b = people.iter().find(|row| row.id == fixture.b).unwrap();
    assert_eq!((b.with_internal, b.on_time_internal), (2, 0));
    assert!(close(b.avg_deviation_days.unwrap(), 7.0));
    assert!(close(b.available_days, 17.0));
    assert!(close(b.performance().unwrap(), 3.0 / 17.0));
}

#[sqlx::test(migrations = "./migrations")]
async fn performance_is_missing_when_nobody_was_available(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let people = metrics::people(&pool, date!(2027 - 02 - 01), date!(2027 - 02 - 28), TODAY)
        .await
        .unwrap();
    let a = people.iter().find(|row| row.id == fixture.a).unwrap();
    assert_eq!(a.performance(), None);
}

#[sqlx::test(migrations = "./migrations")]
async fn capacity_counts_workable_days_absences_and_milestones(pool: PgPool) {
    fixture(&pool).await;
    common::seed_milestones(&pool).await;
    let capacity = metrics::capacity(&pool, JANUARY, date!(2027 - 02 - 01))
        .await
        .unwrap();
    assert_eq!(capacity.len(), 2);
    assert!(close(capacity[0].workable_days, 42.0));
    assert!(close(capacity[0].absence_days, 5.5));
    assert_eq!(capacity[0].milestones_due, 3);
    assert_eq!(capacity[1].milestones_due, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn performance_series_covers_six_months_and_each_person_alone(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let team = metrics::performance_series(&pool, JANUARY, TODAY, None)
        .await
        .unwrap();
    assert_eq!(team.len(), 6);
    assert_eq!(team[0].month_start, date!(2026 - 08 - 01));
    let january = team.last().unwrap();
    assert!(close(january.delivered_estimate_days, 8.0));
    assert!(close(january.available_days, 28.5));
    let own = metrics::performance_series(&pool, JANUARY, TODAY, Some(fixture.a))
        .await
        .unwrap();
    let january = own.last().unwrap();
    assert!(close(january.delivered_estimate_days, 5.0));
    assert!(close(january.performance().unwrap(), 5.0 / 11.5));
    assert!(own[0].performance().is_some());
}

#[sqlx::test(migrations = "./migrations")]
async fn the_compliance_series_groups_by_due_month(pool: PgPool) {
    fixture(&pool).await;
    let series = metrics::compliance_series(&pool, date!(2026 - 08 - 01), JANUARY_END, TODAY, None)
        .await
        .unwrap();
    assert_eq!(series.len(), 1);
    assert_eq!(series[0].month, JANUARY);
    assert_eq!(series[0].due, 3);
    assert_eq!(series[0].on_time_committed, 1);
}
