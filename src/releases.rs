use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::response::Redirect;
use serde::Deserialize;
use sqlx::FromRow;
use time::Date;

use crate::auth::{AnyRole, Auth, Nav, Role, TlOnly};
use crate::calendar::Dates;
use crate::deliverables::{self, DateCell};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

pub struct ReleaseRow {
    id: i64,
    name: String,
    target: Option<String>,
    released: Option<String>,
    total: i64,
    open: i64,
    from_jira: bool,
}

pub struct ReleaseItem {
    id: i64,
    title: String,
    jira_key: Option<String>,
    pap_key: Option<String>,
    status_label: &'static str,
    status_tone: &'static str,
    owner: Option<String>,
    committed: DateCell,
}

#[derive(Template, WebTemplate)]
#[template(path = "releases/list.html")]
pub struct ListPage {
    nav: Option<Nav>,
    is_tl: bool,
    rows: Vec<ReleaseRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "releases/detail.html")]
pub struct DetailPage {
    nav: Option<Nav>,
    is_tl: bool,
    id: i64,
    name: String,
    from_jira: bool,
    target: Option<String>,
    released: Option<String>,
    target_value: String,
    released_value: String,
    items: Vec<ReleaseItem>,
}

#[derive(Deserialize)]
pub struct CreateForm {
    name: String,
    target_date: String,
}

#[derive(Deserialize)]
pub struct UpdateForm {
    name: String,
    target_date: String,
    released_at: String,
}

#[derive(FromRow)]
struct ReleaseRecord {
    id: i64,
    name: String,
    jira_version_id: Option<String>,
    target_date: Option<Date>,
    released_at: Option<Date>,
    total: i64,
    open: i64,
}

#[derive(FromRow)]
struct ItemRecord {
    id: i64,
    title: String,
    jira_key: Option<String>,
    pap_key: Option<String>,
    status: String,
    owner: Option<String>,
    committed_date: Option<Date>,
    original_committed: Option<Date>,
}

macro_rules! release_select {
    () => {
        "select r.id, r.name, r.jira_version_id, r.target_date, r.released_at,
        count(d.id) as total,
        count(d.id) filter (where d.status in ('todo', 'in_progress', 'in_review')) as open
     from releases r left join deliverables d on d.release_id = r.id"
    };
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
) -> Result<ListPage, AppError> {
    let dates = Dates::load(&state.pool).await?;
    let records: Vec<ReleaseRecord> = sqlx::query_as(concat!(
        release_select!(),
        " group by r.id order by r.released_at is not null, r.target_date nulls last, r.id"
    ))
    .fetch_all(&state.pool)
    .await?;
    Ok(ListPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        rows: records
            .into_iter()
            .map(|record| ReleaseRow {
                id: record.id,
                target: record.target_date.map(|date| dates.day(date)),
                released: record.released_at.map(|date| dates.day(date)),
                from_jira: record.jira_version_id.is_some(),
                name: record.name,
                total: record.total,
                open: record.open,
            })
            .collect(),
    })
}

pub async fn detail(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Path(id): Path<i64>,
) -> Result<DetailPage, AppError> {
    let record: Option<ReleaseRecord> =
        sqlx::query_as(concat!(release_select!(), " where r.id = $1 group by r.id"))
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let record = record.ok_or(AppError::NotFound)?;
    let dates = Dates::load(&state.pool).await?;
    let items: Vec<ItemRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, d.pap_key, d.status, u.name as owner,
            d.committed_date, committed_original(d.id) as original_committed
         from deliverables d left join users u on u.id = d.owner_id
         where d.release_id = $1
         order by d.status in ('delivered', 'cancelled'), d.committed_date nulls last, d.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    Ok(DetailPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        id,
        from_jira: record.jira_version_id.is_some(),
        target: record.target_date.map(|date| dates.day(date)),
        released: record.released_at.map(|date| dates.day(date)),
        target_value: record
            .target_date
            .map(|date| date.to_string())
            .unwrap_or_default(),
        released_value: record
            .released_at
            .map(|date| date.to_string())
            .unwrap_or_default(),
        name: record.name,
        items: items
            .into_iter()
            .map(|item| ReleaseItem {
                id: item.id,
                status_label: deliverables::status_label(&item.status),
                status_tone: deliverables::status_tone(&item.status),
                committed: deliverables::date_cell(
                    dates,
                    item.committed_date,
                    item.original_committed,
                ),
                title: item.title,
                jira_key: item.jira_key,
                pap_key: item.pap_key,
                owner: item.owner,
            })
            .collect(),
    })
}

pub async fn create(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Form(form): Form<CreateForm>,
) -> Result<Redirect, AppError> {
    let name = forms::required_text(&form.name, "El nombre", 120)?;
    let target = forms::opt_date(&form.target_date)?;
    let id: i64 =
        sqlx::query_scalar("insert into releases (name, target_date) values ($1, $2) returning id")
            .bind(name)
            .bind(target)
            .fetch_one(&state.pool)
            .await?;
    Ok(Redirect::to(&format!("/releases/{id}")))
}

pub async fn update(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<UpdateForm>,
) -> Result<Redirect, AppError> {
    let jira_version: Option<Option<String>> =
        sqlx::query_scalar("select jira_version_id from releases where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if jira_version.ok_or(AppError::NotFound)?.is_some() {
        return Err(AppError::Conflict(
            "Un release de Jira se edita en Jira".to_string(),
        ));
    }
    let name = forms::required_text(&form.name, "El nombre", 120)?;
    let target = forms::opt_date(&form.target_date)?;
    let released = forms::opt_date(&form.released_at)?;
    sqlx::query("update releases set name = $2, target_date = $3, released_at = $4 where id = $1")
        .bind(id)
        .bind(name)
        .bind(target)
        .bind(released)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/releases/{id}")))
}
