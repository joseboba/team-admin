use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Query, State};
use axum::response::Redirect;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::Date;

use crate::auth::{AnyRole, Auth, Nav, TlOnly};
use crate::calendar::{self, Cell, GridRow, Month};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

pub struct HolidayEntry {
    country_code: String,
    day: Date,
    name: String,
}

pub struct ReviewRow {
    code: String,
    name: String,
    reviewed: bool,
    reviewed_by: String,
}

pub struct CountryRow {
    code: String,
    name: String,
    users: i64,
}

#[derive(Template, WebTemplate)]
#[template(path = "holidays/index.html")]
pub struct HolidaysPage {
    nav: Option<Nav>,
    is_tl: bool,
    month: Month,
    grid: Vec<GridRow>,
    entries: Vec<HolidayEntry>,
    reviews: Vec<ReviewRow>,
    countries: Vec<CountryRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/countries.html")]
pub struct CountriesPage {
    nav: Option<Nav>,
    rows: Vec<CountryRow>,
}

#[derive(Deserialize)]
pub struct MonthQuery {
    month: Option<String>,
}

#[derive(Deserialize)]
pub struct HolidayForm {
    country_code: String,
    day: String,
    name: String,
}

#[derive(Deserialize)]
pub struct HolidayDeleteForm {
    country_code: String,
    day: String,
}

#[derive(Deserialize)]
pub struct ReviewForm {
    country_code: String,
    month: String,
}

#[derive(Deserialize)]
pub struct CountryForm {
    code: String,
    name: String,
}

#[derive(FromRow)]
struct ReviewRecord {
    code: String,
    name: String,
    reviewed: bool,
    reviewed_by: Option<String>,
}

async fn countries(pool: &PgPool) -> Result<Vec<CountryRow>, AppError> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "select c.code, c.name, count(u.id) filter (where u.active)
         from countries c left join users u on u.country_code = c.code
         group by c.code, c.name order by c.name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(code, name, users)| CountryRow { code, name, users })
        .collect())
}

pub async fn unreviewed_month(pool: &PgPool) -> Result<Option<String>, AppError> {
    let today = calendar::today(pool).await?;
    let month = Month::of(today)?;
    let missing: bool = sqlx::query_scalar(
        "select exists (
            select 1 from countries c
            where exists (select 1 from users u where u.country_code = c.code and u.active)
              and not exists (
                  select 1 from holiday_reviews r
                  where r.country_code = c.code and r.month_start = $1
              )
        )",
    )
    .bind(month.first)
    .fetch_one(pool)
    .await?;
    Ok(missing.then_some(month.key))
}

pub async fn month_page(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Query(query): Query<MonthQuery>,
) -> Result<HolidaysPage, AppError> {
    let today = calendar::today(&state.pool).await?;
    let month = Month::from_query(query.month.as_deref(), today)?;
    let countries = countries(&state.pool).await?;
    let records: Vec<(String, Date, String)> = sqlx::query_as(
        "select country_code, day, name from holidays
         where day between $1 and $2 order by day, country_code",
    )
    .bind(month.first)
    .bind(month.last)
    .fetch_all(&state.pool)
    .await?;
    let reviews: Vec<ReviewRecord> = sqlx::query_as(
        "select c.code, c.name, r.reviewed_at is not null as reviewed, u.name as reviewed_by
         from countries c
         left join holiday_reviews r on r.country_code = c.code and r.month_start = $1
         left join users u on u.id = r.reviewed_by
         order by c.name",
    )
    .bind(month.first)
    .fetch_all(&state.pool)
    .await?;

    let grid = countries
        .iter()
        .map(|country| GridRow {
            label: format!("{} · {}", country.code, country.name),
            cells: month
                .days()
                .map(|day| {
                    let holiday = records
                        .iter()
                        .find(|(code, date, _)| *code == country.code && *date == day);
                    match holiday {
                        Some((_, _, name)) => Cell {
                            class: "holiday",
                            text: "F".to_string(),
                            title: name.clone(),
                        },
                        None => Cell {
                            class: if calendar::is_weekend(day) {
                                "weekend"
                            } else {
                                ""
                            },
                            text: String::new(),
                            title: String::new(),
                        },
                    }
                })
                .collect(),
        })
        .collect();
    Ok(HolidaysPage {
        nav: user.nav(),
        is_tl: user.role == crate::auth::Role::Tl,
        grid,
        entries: records
            .into_iter()
            .map(|(country_code, day, name)| HolidayEntry {
                country_code,
                day,
                name,
            })
            .collect(),
        reviews: reviews
            .into_iter()
            .map(|record| ReviewRow {
                code: record.code,
                name: record.name,
                reviewed: record.reviewed,
                reviewed_by: record.reviewed_by.unwrap_or_default(),
            })
            .collect(),
        countries,
        month,
    })
}

fn back_to(month: Date) -> Redirect {
    Redirect::to(&format!("/holidays?month={}", calendar::month_key(month)))
}

pub async fn add(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<HolidayForm>,
) -> Result<Redirect, AppError> {
    let country = forms::country_code(&form.country_code)?;
    let day = forms::parse_date(&form.day)?;
    let name = forms::required_text(&form.name, "El nombre", 120)?;
    sqlx::query("insert into holidays (country_code, day, name) values ($1, $2, $3)")
        .bind(country)
        .bind(day)
        .bind(name)
        .execute(&state.pool)
        .await?;
    Ok(back_to(day))
}

pub async fn remove(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<HolidayDeleteForm>,
) -> Result<Redirect, AppError> {
    let country = forms::country_code(&form.country_code)?;
    let day = forms::parse_date(&form.day)?;
    sqlx::query("delete from holidays where country_code = $1 and day = $2")
        .bind(country)
        .bind(day)
        .execute(&state.pool)
        .await?;
    Ok(back_to(day))
}

pub async fn review(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Form(form): Form<ReviewForm>,
) -> Result<Redirect, AppError> {
    let country = forms::country_code(&form.country_code)?;
    let month = Month::parse(&form.month)?;
    sqlx::query(
        "insert into holiday_reviews (country_code, month_start, reviewed_by)
         values ($1, $2, $3)
         on conflict (country_code, month_start)
         do update set reviewed_by = excluded.reviewed_by, reviewed_at = now()",
    )
    .bind(country)
    .bind(month.first)
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    Ok(back_to(month.first))
}

pub async fn countries_list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<CountriesPage, AppError> {
    Ok(CountriesPage {
        nav: user.nav(),
        rows: countries(&state.pool).await?,
    })
}

pub async fn country_create(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<CountryForm>,
) -> Result<Redirect, AppError> {
    let code = forms::country_code(&form.code)?;
    let name = forms::required_text(&form.name, "El nombre", 80)?;
    sqlx::query("insert into countries (code, name) values ($1, $2)")
        .bind(code)
        .bind(name)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/countries"))
}
