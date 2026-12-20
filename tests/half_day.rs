mod common;

use sqlx::PgPool;

struct Early<'a> {
    code: &'a str,
    unit: &'a str,
    day: (&'a str, &'a str),
    hours: Option<&'a str>,
    status: &'a str,
}

async fn insert(pool: &PgPool, user: i64, tl: i64, absence: Early<'_>) {
    sqlx::query(
        "insert into absences (user_id, absence_type_id, unit, start_date, end_date, hours, status,
            decided_by, decided_at)
         select $1, t.id, $4, $5::date, $6::date, $7::text::numeric, $8,
            case when $8 = 'approved' then $2 end, case when $8 = 'approved' then now() end
         from absence_types t where t.code = $3",
    )
    .bind(user)
    .bind(tl)
    .bind(absence.code)
    .bind(absence.unit)
    .bind(absence.day.0)
    .bind(absence.day.1)
    .bind(absence.hours)
    .bind(absence.status)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn migration_turns_hourly_earlys_into_half_and_full_days(pool: PgPool) {
    let migrator = sqlx::migrate!("./migrations");
    migrator.run_to(6, &pool).await.unwrap();
    let seeded = common::seed_users(&pool).await;
    let (user, tl) = (seeded.dev_a, seeded.tl);
    sqlx::query(
        "insert into absence_quotas (user_id, absence_type_id, period_start, amount)
         select $1, id, '2027-02-01', 8 from absence_types where code = 'early'",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-01", "2027-02-01"),
            hours: Some("2"),
            status: "approved",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-02", "2027-02-02"),
            hours: Some("4"),
            status: "pending",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-08", "2027-02-08"),
            hours: Some("4.5"),
            status: "pending",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-09", "2027-02-09"),
            hours: Some("3"),
            status: "approved",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-09", "2027-02-09"),
            hours: Some("3"),
            status: "pending",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "vacation",
            unit: "day",
            day: ("2027-02-10", "2027-02-11"),
            hours: None,
            status: "approved",
        },
    )
    .await;
    insert(
        &pool,
        user,
        tl,
        Early {
            code: "early",
            unit: "hour",
            day: ("2027-02-10", "2027-02-10"),
            hours: Some("1"),
            status: "approved",
        },
    )
    .await;

    migrator.run_to(7, &pool).await.unwrap();

    let early: (String, String) =
        sqlx::query_as("select unit, measure from absence_types where code = 'early'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(early, ("day".to_string(), "days".to_string()));
    let rows: Vec<(String, String, bool, Option<f64>)> = sqlx::query_as(
        "select start_date::text, status, half_day, hours::float8
         from absences a join absence_types t on t.id = a.absence_type_id
         where t.code = 'early' order by start_date, a.id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let expected = [
        ("2027-02-01", "approved", true),
        ("2027-02-02", "pending", true),
        ("2027-02-08", "pending", false),
        ("2027-02-09", "approved", false),
        ("2027-02-09", "cancelled", true),
        ("2027-02-10", "cancelled", true),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (day, status, half)) in rows.iter().zip(expected) {
        assert_eq!(
            (row.0.as_str(), row.1.as_str(), row.2, row.3),
            (day, status, half, None)
        );
    }
    let quota: f64 = sqlx::query_scalar(
        "select amount::float8 from absence_quotas where user_id = $1 and period_start = '2027-02-01'",
    )
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(quota, 1.0);
    let used: f64 = sqlx::query_scalar(
        "select absence_usage($1, (select id from absence_types where code = 'early'), 'approved', '2027-02-01', '2027-02-28')::float8",
    )
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(used, 1.5);

    migrator.run(&pool).await.unwrap();
    let quotas: i64 = sqlx::query_scalar("select count(*) from absence_quotas")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(quotas, 0);
}
