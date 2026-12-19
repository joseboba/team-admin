use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::FromRow;
use time::Date;

use crate::auth::{AnyRole, Auth, CurrentUser, Nav, Role, TlOnly};
use crate::calendar::Dates;
use crate::deliverables::{self, DateCell};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Errors, Htmx};

const LIST: &str = "/releases";

pub struct ReleaseRow {
    id: i64,
    name: String,
    target: Option<String>,
    released: Option<String>,
    total: i64,
    open: i64,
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
    show_committed: bool,
    target: Option<String>,
    released: Option<String>,
    items: Vec<ReleaseItem>,
}

#[derive(Template)]
#[template(path = "releases/form.html")]
pub struct ReleaseForm {
    editing: bool,
    id: i64,
    name: String,
    target_date: String,
    released_at: String,
    errors: Errors,
}

#[derive(Deserialize, Default)]
pub struct ReleaseInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    target_date: String,
    #[serde(default)]
    released_at: String,
}

#[derive(FromRow)]
struct ReleaseRecord {
    id: i64,
    name: String,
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
        "select r.id, r.name, r.target_date, r.released_at,
        count(d.id) as total,
        count(d.id) filter (where d.status in ('todo', 'in_progress', 'in_review')) as open
     from releases r left join deliverables d
        on d.release_id = r.id and ($1::bigint is null or d.owner_id = $1)"
    };
}

fn owner_scope(user: &CurrentUser) -> Option<i64> {
    (user.role == Role::Dev).then_some(user.id)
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
    .bind(owner_scope(&user))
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
    let owner = owner_scope(&user);
    let record: Option<ReleaseRecord> =
        sqlx::query_as(concat!(release_select!(), " where r.id = $2 group by r.id"))
            .bind(owner)
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let record = record.ok_or(AppError::NotFound)?;
    let dates = Dates::load(&state.pool).await?;
    let items: Vec<ItemRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, d.pap_key, d.status, u.name as owner,
            d.committed_date, committed_original(d.id) as original_committed
         from deliverables d left join users u on u.id = d.owner_id
         where d.release_id = $1 and ($2::bigint is null or d.owner_id = $2)
         order by d.status in ('delivered', 'cancelled'), d.committed_date nulls last, d.id",
    )
    .bind(id)
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;
    Ok(DetailPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        id,
        show_committed: user.role != Role::Dev,
        target: record.target_date.map(|date| dates.day(date)),
        released: record.released_at.map(|date| dates.day(date)),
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
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(input): Form<ReleaseInput>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let name = errors.check("name", forms::required_text(&input.name, "El nombre", 120));
    let target = errors.check("target_date", forms::opt_date(&input.target_date));
    if let (Some(name), Some(target)) = (name, target) {
        let id: i64 = sqlx::query_scalar(
            "insert into releases (name, target_date) values ($1, $2) returning id",
        )
        .bind(name)
        .bind(target)
        .fetch_one(&state.pool)
        .await?;
        return Ok(ui::saved(htmx, "Release creado", &format!("{LIST}/{id}")));
    }
    let form = form_view(false, 0, &input, errors);
    ui::dialog(
        htmx,
        user.nav(),
        "Nuevo release",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

fn form_view(editing: bool, id: i64, input: &ReleaseInput, errors: Errors) -> ReleaseForm {
    ReleaseForm {
        editing,
        id,
        name: input.name.clone(),
        target_date: input.target_date.clone(),
        released_at: input.released_at.clone(),
        errors,
    }
}

pub async fn new_form(Auth(user, _): Auth<TlOnly>, Htmx(htmx): Htmx) -> Result<Response, AppError> {
    let form = form_view(false, 0, &ReleaseInput::default(), Errors::default());
    ui::dialog(htmx, user.nav(), "Nuevo release", StatusCode::OK, &form)
}

async fn find(state: &AppState, id: i64) -> Result<ReleaseRecord, AppError> {
    let record: Option<ReleaseRecord> =
        sqlx::query_as(concat!(release_select!(), " where r.id = $2 group by r.id"))
            .bind(None::<i64>)
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    record.ok_or(AppError::NotFound)
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = find(&state, id).await?;
    let input = ReleaseInput {
        name: record.name,
        target_date: record
            .target_date
            .map(|date| date.to_string())
            .unwrap_or_default(),
        released_at: record
            .released_at
            .map(|date| date.to_string())
            .unwrap_or_default(),
    };
    let form = form_view(true, id, &input, Errors::default());
    ui::dialog(htmx, user.nav(), "Editar release", StatusCode::OK, &form)
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(input): Form<ReleaseInput>,
) -> Result<Response, AppError> {
    find(&state, id).await?;
    let mut errors = Errors::default();
    let name = errors.check("name", forms::required_text(&input.name, "El nombre", 120));
    let target = errors.check("target_date", forms::opt_date(&input.target_date));
    let released = errors.check("released_at", forms::opt_date(&input.released_at));
    if let (Some(name), Some(target), Some(released)) = (name, target, released) {
        sqlx::query(
            "update releases set name = $2, target_date = $3, released_at = $4 where id = $1",
        )
        .bind(id)
        .bind(name)
        .bind(target)
        .bind(released)
        .execute(&state.pool)
        .await?;
        return Ok(ui::saved(
            htmx,
            "Release actualizado",
            &format!("{LIST}/{id}"),
        ));
    }
    let form = form_view(true, id, &input, errors);
    ui::dialog(
        htmx,
        user.nav(),
        "Editar release",
        StatusCode::UNPROCESSABLE_ENTITY,
        &form,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = find(&state, id).await?;
    let mut confirm = ui::confirm_for(
        format!("¿Eliminar {}?", record.name),
        "El release se elimina por completo.".to_string(),
        format!("{LIST}/{id}/delete"),
        "Eliminar",
        LIST,
    );
    if record.total > 0 {
        confirm.title = format!("{} no se puede eliminar", record.name);
        confirm.message = format!(
            "Tiene {} entregables asignados. Muévelos a otro release o cancélalos para poder eliminarlo.",
            record.total
        );
        confirm.notice_only = true;
    }
    ui::dialog(
        htmx,
        user.nav(),
        "Eliminar release",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let record = find(&state, id).await?;
    if record.total > 0 {
        return Err(AppError::Conflict(format!(
            "El release tiene {} entregables asignados y no se puede eliminar",
            record.total
        )));
    }
    sqlx::query("delete from releases where id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(ui::saved(htmx, "Release eliminado", LIST))
}
