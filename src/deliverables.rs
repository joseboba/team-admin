use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sqlx::{FromRow, PgConnection, PgPool};
use time::Date;

use crate::auth::{AnyRole, Auth, CurrentUser, DevOnly, Nav, Role, TlOnly, TlOrDev};
use crate::calendar::{self, Dates};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, Picker, choice};

const MAX_ESTIMATE: f64 = 9999.9;
const MAX_NOTE: usize = 1000;

const STATUSES: [(&str, &str, &str); 5] = [
    ("todo", "Por hacer", "is-neutral"),
    ("in_progress", "En curso", "is-teal"),
    ("in_review", "En revisión", "is-amber"),
    ("delivered", "Entregado", "is-green"),
    ("cancelled", "Cancelado", "is-red"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateField {
    Committed,
    Internal,
}

impl DateField {
    pub fn as_str(self) -> &'static str {
        match self {
            DateField::Committed => "committed",
            DateField::Internal => "internal",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DateField::Committed => "Fecha comprometida",
            DateField::Internal => "Fecha interna",
        }
    }

    pub fn parse(value: &str) -> Result<DateField, AppError> {
        match value {
            "committed" => Ok(DateField::Committed),
            "internal" => Ok(DateField::Internal),
            _ => Err(AppError::Validation(
                "La fecha elegida no es válida".to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasonCategory {
    Scope,
    ExternalDependency,
    Estimation,
    Absence,
    Bug,
}

impl ReasonCategory {
    pub const ALL: [ReasonCategory; 5] = [
        ReasonCategory::Scope,
        ReasonCategory::ExternalDependency,
        ReasonCategory::Estimation,
        ReasonCategory::Absence,
        ReasonCategory::Bug,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReasonCategory::Scope => "scope",
            ReasonCategory::ExternalDependency => "external_dependency",
            ReasonCategory::Estimation => "estimation",
            ReasonCategory::Absence => "absence",
            ReasonCategory::Bug => "bug",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ReasonCategory::Scope => "Cambio de alcance",
            ReasonCategory::ExternalDependency => "Dependencia externa",
            ReasonCategory::Estimation => "Estimación",
            ReasonCategory::Absence => "Ausencia",
            ReasonCategory::Bug => "Defecto",
        }
    }

    fn parse(value: &str) -> Result<ReasonCategory, AppError> {
        ReasonCategory::ALL
            .into_iter()
            .find(|category| category.as_str() == value)
            .ok_or_else(|| AppError::Validation("La categoría del motivo no es válida".to_string()))
    }
}

fn category_label(value: &str) -> &'static str {
    if value == "initial" {
        "Fecha inicial"
    } else {
        ReasonCategory::parse(value).map_or("", ReasonCategory::label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Initial,
    Categorized {
        category: ReasonCategory,
        note: String,
    },
}

pub fn reason_for(old: Option<Date>, category: &str, note: &str) -> Result<Reason, AppError> {
    if old.is_none() {
        return Ok(Reason::Initial);
    }
    let category = ReasonCategory::parse(category)?;
    let note = note.trim();
    if note.is_empty() || note.chars().count() > MAX_NOTE {
        return Err(AppError::Validation(format!(
            "La nota es obligatoria y admite hasta {MAX_NOTE} caracteres"
        )));
    }
    Ok(Reason::Categorized {
        category,
        note: note.to_string(),
    })
}

pub async fn current_dates(
    conn: &mut PgConnection,
    deliverable_id: i64,
) -> Result<(Option<Date>, Option<Date>), AppError> {
    let dates: Option<(Option<Date>, Option<Date>)> = sqlx::query_as(
        "select committed_date, internal_date from deliverables where id = $1 for update",
    )
    .bind(deliverable_id)
    .fetch_optional(conn)
    .await?;
    dates.ok_or(AppError::NotFound)
}

pub async fn apply_date_change(
    conn: &mut PgConnection,
    deliverable_id: i64,
    field: DateField,
    new_date: Date,
    reason: Reason,
    changed_by: i64,
) -> Result<i64, AppError> {
    let (committed, internal) = current_dates(conn, deliverable_id).await?;
    let old = match field {
        DateField::Committed => committed,
        DateField::Internal => internal,
    };
    if old == Some(new_date) {
        return Err(AppError::Validation(
            "La fecha nueva es igual a la actual".to_string(),
        ));
    }
    let (committed_after, internal_after) = match field {
        DateField::Committed => (Some(new_date), internal),
        DateField::Internal => (committed, Some(new_date)),
    };
    if let (Some(committed), Some(internal)) = (committed_after, internal_after)
        && internal > committed
    {
        return Err(AppError::Validation(
            "La fecha interna no puede ser posterior a la comprometida".to_string(),
        ));
    }
    let (category, note) = match (old, reason) {
        (None, Reason::Initial) => ("initial", None),
        (Some(_), Reason::Categorized { category, note }) if !note.trim().is_empty() => {
            (category.as_str(), Some(note.trim().to_string()))
        }
        (None, _) => {
            return Err(AppError::Validation(
                "La primera fecha se registra sin motivo".to_string(),
            ));
        }
        _ => {
            return Err(AppError::Validation(
                "Cambiar una fecha requiere categoría y nota".to_string(),
            ));
        }
    };
    let change_id: i64 = sqlx::query_scalar(
        "insert into date_changes
            (deliverable_id, field, old_date, new_date, reason_category, reason_note, source, changed_by)
         values ($1, $2, $3, $4, $5, $6, 'portal', $7)
         returning id",
    )
    .bind(deliverable_id)
    .bind(field.as_str())
    .bind(old)
    .bind(new_date)
    .bind(category)
    .bind(note)
    .bind(changed_by)
    .fetch_one(&mut *conn)
    .await?;
    let update = match field {
        DateField::Committed => "update deliverables set committed_date = $2 where id = $1",
        DateField::Internal => "update deliverables set internal_date = $2 where id = $1",
    };
    sqlx::query(update)
        .bind(deliverable_id)
        .bind(new_date)
        .execute(&mut *conn)
        .await?;
    Ok(change_id)
}

pub struct DateCell {
    pub label: Option<String>,
    pub original: Option<String>,
}

pub fn date_cell(dates: Dates, current: Option<Date>, original: Option<Date>) -> DateCell {
    DateCell {
        label: current.map(|date| dates.day(date)),
        original: original
            .filter(|original| Some(*original) != current)
            .map(|original| dates.day(original)),
    }
}

pub fn status_label(status: &str) -> &'static str {
    STATUSES
        .iter()
        .find(|(value, _, _)| *value == status)
        .map_or("", |(_, label, _)| label)
}

pub fn status_tone(status: &str) -> &'static str {
    STATUSES
        .iter()
        .find(|(value, _, _)| *value == status)
        .map_or("is-neutral", |(_, _, tone)| tone)
}

fn status_choices(selected: Option<&str>, allow_cancelled: bool) -> Vec<Choice> {
    STATUSES
        .iter()
        .filter(|(value, _, _)| allow_cancelled || *value != "cancelled")
        .map(|(value, label, _)| choice(value, label, selected == Some(*value)))
        .collect()
}

fn category_choices(selected: Option<&str>) -> Vec<Choice> {
    ReasonCategory::ALL
        .into_iter()
        .map(|category| {
            choice(
                category.as_str(),
                category.label(),
                selected == Some(category.as_str()),
            )
        })
        .collect()
}

async fn owner_choices(pool: &PgPool, selected: Option<i64>) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "select id, name from users where active and role in ('tl', 'dev') order by name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| choice(id, name, selected == Some(id)))
        .collect())
}

async fn release_choices(pool: &PgPool, selected: Option<i64>) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as("select id, name from releases order by name")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| choice(id, name, selected == Some(id)))
        .collect())
}

async fn milestone_choices(pool: &PgPool, selected: Option<i64>) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "select id, title from milestones order by product, start_date nulls last, id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, title)| choice(id, title, selected == Some(id)))
        .collect())
}

pub struct ProgressCell {
    pub value: i16,
    pub fill: i16,
    pub href: Option<String>,
}

pub fn progress_cell(value: i16, editable_id: Option<i64>) -> ProgressCell {
    ProgressCell {
        value,
        fill: value * 6 / 5,
        href: editable_id.map(|id| format!("/deliverables/{id}/progress")),
    }
}

pub struct ListRow {
    id: i64,
    title: String,
    jira_key: Option<String>,
    status_label: &'static str,
    status_tone: &'static str,
    owner: Option<String>,
    release: Option<String>,
    progress: ProgressCell,
    committed: DateCell,
    internal: DateCell,
    can_edit: bool,
    can_cancel: bool,
}

pub struct HistoryRow {
    when: String,
    field_label: &'static str,
    old: Option<String>,
    new: String,
    category: &'static str,
    note: Option<String>,
    author: String,
}

pub struct RequestLine {
    id: i64,
    deliverable_id: i64,
    title: String,
    jira_key: Option<String>,
    field_label: &'static str,
    is_committed: bool,
    current: Option<String>,
    proposed: String,
    requester: Option<String>,
    categories: Vec<Choice>,
    note: String,
    created: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "deliverables/list.html")]
pub struct ListPage {
    nav: Option<Nav>,
    is_tl: bool,
    show_committed: bool,
    rows: Vec<ListRow>,
    owners: Vec<Choice>,
    releases: Vec<Choice>,
    milestones: Vec<Choice>,
    statuses: Vec<Choice>,
    no_errors: Errors,
}

#[derive(Template, WebTemplate)]
#[template(path = "deliverables/_table.html")]
pub struct TablePartial {
    show_committed: bool,
    rows: Vec<ListRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "deliverables/detail.html")]
pub struct DetailPage {
    nav: Option<Nav>,
    id: i64,
    title: String,
    jira_key: Option<String>,
    status_label: &'static str,
    status_tone: &'static str,
    owner: Option<String>,
    release: Option<(i64, String)>,
    milestone: Option<(i64, String)>,
    pap_key: Option<String>,
    estimate: Option<String>,
    committed: DateCell,
    internal: DateCell,
    delivered: Option<String>,
    progress: ProgressCell,
    show_committed: bool,
    is_tl: bool,
    can_propose: bool,
    can_set_status: bool,
    can_set_progress: bool,
    can_cancel: bool,
    history: Vec<HistoryRow>,
    requests: Vec<RequestLine>,
}

#[derive(Template)]
#[template(path = "deliverables/form.html")]
pub struct DeliverableForm {
    editing: bool,
    action: String,
    cancel_href: String,
    picker: Option<Picker>,
    owners: Vec<Choice>,
    releases: Vec<Choice>,
    milestones: Vec<Choice>,
    statuses: Vec<Choice>,
    fields: DeliverableFields,
    errors: Errors,
}

#[derive(Template)]
#[template(path = "deliverables/dates_form.html")]
pub struct DatesDialog {
    action: String,
    cancel_href: String,
    title: &'static str,
    submit_label: &'static str,
    fields: Vec<Choice>,
    categories: Vec<Choice>,
    new_date: String,
    reason_note: String,
    errors: Errors,
}

#[derive(Template)]
#[template(path = "deliverables/status_form.html")]
pub struct StatusDialog {
    id: i64,
    statuses: Vec<Choice>,
    errors: Errors,
}

#[derive(Template)]
#[template(path = "deliverables/progress_form.html")]
pub struct ProgressDialog {
    id: i64,
    progress: String,
    errors: Errors,
}

#[derive(Template)]
#[template(path = "date_requests/approve_form.html")]
pub struct ApproveDialog {
    row: RequestLine,
    internal_date: String,
    errors: Errors,
}

#[derive(Template, WebTemplate)]
#[template(path = "date_requests/inbox.html")]
pub struct RequestsPage {
    nav: Option<Nav>,
    rows: Vec<RequestLine>,
}

#[derive(Deserialize)]
pub struct ListQuery {
    owner: Option<String>,
    release: Option<String>,
    milestone: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
pub struct NewQuery {
    pub date: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
pub struct DeliverableFields {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub jira_key: String,
    #[serde(default)]
    pub pap_key: String,
    #[serde(default)]
    pub estimate_days: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub release_id: String,
    #[serde(default)]
    pub milestone_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub committed_date: String,
    #[serde(default)]
    pub internal_date: String,
    #[serde(default)]
    pub progress: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub picker: String,
}

#[derive(Deserialize)]
pub struct StatusForm {
    #[serde(default)]
    status: String,
}

#[derive(Deserialize)]
pub struct ProgressForm {
    #[serde(default)]
    progress: String,
}

#[derive(Deserialize, Default)]
pub struct DatesForm {
    #[serde(default)]
    field: String,
    #[serde(default)]
    new_date: String,
    #[serde(default)]
    reason_category: String,
    #[serde(default)]
    reason_note: String,
}

#[derive(Deserialize)]
pub struct ApproveForm {
    #[serde(default)]
    reason_category: String,
    #[serde(default)]
    reason_note: String,
    #[serde(default)]
    internal_date: String,
}

#[derive(FromRow)]
struct ListRecord {
    id: i64,
    title: String,
    jira_key: Option<String>,
    status: String,
    progress: i16,
    owner: Option<String>,
    release: Option<String>,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    original_committed: Option<Date>,
}

#[derive(FromRow)]
struct EditRecord {
    title: String,
    jira_key: Option<String>,
    pap_key: Option<String>,
    estimate_days: Option<f64>,
    owner_id: Option<i64>,
    release_id: Option<i64>,
    milestone_id: Option<i64>,
    color: Option<String>,
    progress: i16,
}

#[derive(FromRow)]
struct DetailRecord {
    title: String,
    jira_key: Option<String>,
    pap_key: Option<String>,
    release_id: Option<i64>,
    release: Option<String>,
    milestone_id: Option<i64>,
    milestone: Option<String>,
    owner_id: Option<i64>,
    owner: Option<String>,
    estimate_days: Option<f64>,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    original_committed: Option<Date>,
    delivered_on: Option<Date>,
    status: String,
    progress: i16,
}

#[derive(FromRow)]
struct HistoryRecord {
    changed_on: Date,
    field: String,
    old_date: Option<Date>,
    new_date: Date,
    reason_category: String,
    reason_note: Option<String>,
    source: String,
    author: Option<String>,
}

#[derive(FromRow)]
struct RequestRecord {
    id: i64,
    deliverable_id: i64,
    title: String,
    jira_key: Option<String>,
    field: String,
    current_value: Option<Date>,
    new_date: Date,
    reason_category: Option<String>,
    reason_note: Option<String>,
    requester: Option<String>,
    created_on: Date,
}

fn parse_filter(value: &Option<String>) -> Result<Option<i64>, AppError> {
    forms::opt_id(value.as_deref().unwrap_or_default())
}

fn request_line(dates: Dates, record: RequestRecord) -> RequestLine {
    let field = DateField::parse(&record.field).unwrap_or(DateField::Committed);
    RequestLine {
        id: record.id,
        deliverable_id: record.deliverable_id,
        title: record.title,
        jira_key: record.jira_key,
        field_label: field.label(),
        is_committed: field == DateField::Committed,
        current: record.current_value.map(|date| dates.day(date)),
        proposed: dates.day(record.new_date),
        requester: record.requester,
        categories: category_choices(record.reason_category.as_deref()),
        note: record.reason_note.unwrap_or_default(),
        created: dates.day(record.created_on),
    }
}

macro_rules! request_select {
    () => {
        "select r.id, r.deliverable_id, d.title, d.jira_key, r.field,
        case when r.field = 'committed' then d.committed_date else d.internal_date end as current_value,
        r.new_date, r.reason_category, r.reason_note, u.name as requester,
        r.created_at::date as created_on
     from date_change_requests r
     join deliverables d on d.id = r.deliverable_id
     left join users u on u.id = r.requested_by"
    };
}

pub async fn pending_requests(pool: &PgPool) -> Result<i64, AppError> {
    Ok(
        sqlx::query_scalar("select count(*) from date_change_requests where status = 'pending'")
            .fetch_one(pool)
            .await?,
    )
}

fn with_blank(mut choices: Vec<Choice>, label: &str) -> Vec<Choice> {
    let none_selected = !choices.iter().any(|option| option.selected);
    choices.insert(0, choice("", label, none_selected));
    choices
}

fn detail_href(id: i64) -> String {
    format!("/deliverables/{id}")
}

pub fn cancellable(status: &str) -> bool {
    !matches!(status, "cancelled" | "delivered")
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Response, AppError> {
    let is_dev = user.role == Role::Dev;
    let owner = if is_dev {
        Some(user.id)
    } else {
        parse_filter(&query.owner)?
    };
    let release = parse_filter(&query.release)?;
    let milestone = if is_dev {
        None
    } else {
        parse_filter(&query.milestone)?
    };
    let status = query.status.as_deref().filter(|value| !value.is_empty());
    if let Some(value) = status
        && !STATUSES.iter().any(|(known, _, _)| *known == value)
    {
        return Err(AppError::Validation("El estado no es válido".to_string()));
    }
    let is_tl = user.role == Role::Tl;
    let can_progress = user.role != Role::Manager;
    let dates = Dates::load(&state.pool).await?;
    let records: Vec<ListRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, d.status, d.progress, u.name as owner, r.name as release,
            d.committed_date, d.internal_date, committed_original(d.id) as original_committed
         from deliverables d
         left join users u on u.id = d.owner_id
         left join releases r on r.id = d.release_id
         where ($1::bigint is null or d.owner_id = $1)
           and ($2::bigint is null or d.release_id = $2)
           and ($3::text is null or d.status = $3)
           and ($4::bigint is null or d.milestone_id = $4)
         order by d.status in ('delivered', 'cancelled'), d.committed_date nulls last, d.id",
    )
    .bind(owner)
    .bind(release)
    .bind(status)
    .bind(milestone)
    .fetch_all(&state.pool)
    .await?;
    let rows = records
        .into_iter()
        .map(|record| ListRow {
            id: record.id,
            status_label: status_label(&record.status),
            status_tone: status_tone(&record.status),
            committed: date_cell(dates, record.committed_date, record.original_committed),
            internal: date_cell(dates, record.internal_date, None),
            can_edit: is_tl,
            can_cancel: is_tl && cancellable(&record.status),
            progress: progress_cell(
                record.progress,
                (can_progress && cancellable(&record.status)).then_some(record.id),
            ),
            title: record.title,
            jira_key: record.jira_key,
            owner: record.owner,
            release: record.release,
        })
        .collect();
    if headers.contains_key("hx-request") {
        return Ok(TablePartial {
            show_committed: !is_dev,
            rows,
        }
        .into_response());
    }
    Ok(ListPage {
        nav: user.nav(),
        is_tl,
        show_committed: !is_dev,
        rows,
        owners: with_blank(owner_choices(&state.pool, owner).await?, "Todos"),
        releases: with_blank(release_choices(&state.pool, release).await?, "Todos"),
        milestones: with_blank(milestone_choices(&state.pool, milestone).await?, "Todos"),
        statuses: with_blank(status_choices(status, true), "Todos"),
        no_errors: Errors::default(),
    }
    .into_response())
}

fn pap_key(value: &str) -> Result<Option<String>, AppError> {
    match forms::opt_text(value) {
        Some(key) if !forms::is_issue_key(&key) => Err(AppError::Validation(
            "La clave PAP no es válida, usa el formato PAP-123".to_string(),
        )),
        other => Ok(other),
    }
}

fn story_key(value: &str) -> Result<Option<String>, AppError> {
    match forms::opt_text(value) {
        Some(key) if !forms::is_issue_key(&key) => Err(AppError::Validation(
            "La clave de la historia no es válida, usa el formato F2026-250 o PAP-123".to_string(),
        )),
        other => Ok(other),
    }
}

async fn story_taken(
    pool: &PgPool,
    story: &Option<Option<String>>,
    except: i64,
) -> Result<bool, AppError> {
    let Some(Some(key)) = story else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "select exists (select 1 from deliverables where jira_key = $1 and id <> $2)",
    )
    .bind(key)
    .bind(except)
    .fetch_one(pool)
    .await?)
}

fn estimate(value: &str) -> Result<Option<String>, AppError> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    let amount = forms::parse_amount(value, "La estimación", MAX_ESTIMATE)?;
    if amount <= 0.0 {
        return Err(AppError::Validation(
            "La estimación debe ser mayor que 0".to_string(),
        ));
    }
    Ok(Some(format!("{amount:.1}")))
}

fn parse_progress(value: &str) -> Result<i16, AppError> {
    value
        .trim()
        .parse::<i16>()
        .ok()
        .filter(|progress| (0..=100).contains(progress))
        .ok_or_else(|| {
            AppError::Validation("El avance debe ser un número entero entre 0 y 100".to_string())
        })
}

fn known_status(value: &str) -> Result<&str, AppError> {
    STATUSES
        .iter()
        .find(|(known, _, _)| *known == value)
        .map(|(known, _, _)| *known)
        .ok_or_else(|| AppError::Validation("El estado no es válido".to_string()))
}

async fn render_form(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    status: StatusCode,
    fields: DeliverableFields,
    editing: Option<i64>,
    errors: Errors,
) -> Result<Response, AppError> {
    let owner = forms::opt_id(&fields.owner_id).ok().flatten();
    let release = forms::opt_id(&fields.release_id).ok().flatten();
    let milestone = forms::opt_id(&fields.milestone_id).ok().flatten();
    let status_value = if fields.status.is_empty() {
        "todo"
    } else {
        &fields.status
    };
    let picker = (viewer.role == Role::Tl && editing.is_none() && fields.picker == "1")
        .then(|| ui::picker("deliverable", &fields.committed_date));
    let form = DeliverableForm {
        editing: editing.is_some(),
        action: editing.map_or_else(
            || "/deliverables".to_string(),
            |id| format!("/deliverables/{id}"),
        ),
        cancel_href: if fields.picker == "1" {
            "/".to_string()
        } else {
            "/deliverables".to_string()
        },
        picker,
        owners: with_blank(owner_choices(&state.pool, owner).await?, "Sin responsable"),
        releases: with_blank(release_choices(&state.pool, release).await?, "Sin release"),
        milestones: with_blank(milestone_choices(&state.pool, milestone).await?, "Sin hito"),
        statuses: status_choices(Some(status_value), true),
        fields,
        errors,
    };
    let title = if editing.is_some() {
        "Editar entregable"
    } else if form.picker.is_some() {
        "Nueva actividad"
    } else {
        "Nuevo entregable"
    };
    ui::dialog(htmx, viewer.nav(), title, status, &form)
}

pub async fn new_form_for(
    state: &AppState,
    viewer: &CurrentUser,
    htmx: bool,
    date: Option<String>,
    picker: bool,
) -> Result<Response, AppError> {
    let fields = DeliverableFields {
        committed_date: date
            .filter(|value| forms::parse_date(value).is_ok())
            .unwrap_or_default(),
        status: "todo".to_string(),
        picker: if picker {
            "1".to_string()
        } else {
            String::new()
        },
        ..DeliverableFields::default()
    };
    render_form(
        state,
        viewer,
        htmx,
        StatusCode::OK,
        fields,
        None,
        Errors::default(),
    )
    .await
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Query(query): Query<NewQuery>,
) -> Result<Response, AppError> {
    new_form_for(&state, &user, htmx, query.date, false).await
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(fields): Form<DeliverableFields>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let title = errors.check(
        "title",
        forms::required_text(&fields.title, "El título", 300),
    );
    let story = errors.check("jira_key", story_key(&fields.jira_key));
    if story_taken(&state.pool, &story, 0).await? {
        errors.add("jira_key", "Esa historia ya está registrada".to_string());
    }
    let pap = errors.check("pap_key", pap_key(&fields.pap_key));
    let estimate = errors.check("estimate_days", estimate(&fields.estimate_days));
    let owner = errors.check("owner_id", forms::opt_id(&fields.owner_id));
    let release = errors.check("release_id", forms::opt_id(&fields.release_id));
    let milestone = errors.check("milestone_id", forms::opt_id(&fields.milestone_id));
    let status = if fields.status.is_empty() {
        Some("todo")
    } else {
        errors.check("status", known_status(&fields.status))
    };
    let committed = errors.check("committed_date", forms::opt_date(&fields.committed_date));
    let internal = errors.check("internal_date", forms::opt_date(&fields.internal_date));
    let color = errors.check("color", forms::opt_color(&fields.color));
    if let (Some(committed), Some(internal)) = (committed, internal)
        && let (Some(committed), Some(internal)) = (committed, internal)
        && internal > committed
    {
        errors.add(
            "internal_date",
            "La fecha interna no puede ser posterior a la comprometida".to_string(),
        );
    }
    if errors.is_empty()
        && let (
            Some(title),
            Some(story),
            Some(pap),
            Some(estimate),
            Some(owner),
            Some(release),
            Some(milestone),
            Some(status),
            Some(committed),
            Some(internal),
            Some(color),
        ) = (
            title, story, pap, estimate, owner, release, milestone, status, committed, internal,
            color,
        )
    {
        let mut tx = state.pool.begin().await?;
        let id: i64 = sqlx::query_scalar(
            "insert into deliverables (title, jira_key, pap_key, estimate_days, owner_id, release_id, status, delivered_on, color, milestone_id)
             values ($1, $2, $3, $4::text::numeric, $5, $6, $7, case when $7 = 'delivered' then current_date end, $8, $9)
             returning id",
        )
        .bind(title)
        .bind(story)
        .bind(pap)
        .bind(estimate)
        .bind(owner)
        .bind(release)
        .bind(status)
        .bind(color)
        .bind(milestone)
        .fetch_one(&mut *tx)
        .await?;
        for (field, date) in [
            (DateField::Committed, committed),
            (DateField::Internal, internal),
        ] {
            if let Some(date) = date {
                apply_date_change(&mut tx, id, field, date, Reason::Initial, user.id).await?;
            }
        }
        tx.commit().await?;
        let fallback = match committed {
            Some(date) if fields.picker == "1" => {
                format!("/?month={}", calendar::month_key(date))
            }
            _ => detail_href(id),
        };
        return Ok(ui::saved(htmx, "Entregable creado", &fallback));
    }
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::UNPROCESSABLE_ENTITY,
        fields,
        None,
        errors,
    )
    .await
}

async fn edit_fields(state: &AppState, id: i64) -> Result<DeliverableFields, AppError> {
    let record: Option<EditRecord> = sqlx::query_as(
        "select title, jira_key, pap_key, estimate_days::float8 as estimate_days, owner_id,
            release_id, milestone_id, color, progress
         from deliverables where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let record = record.ok_or(AppError::NotFound)?;
    Ok(DeliverableFields {
        title: record.title,
        jira_key: record.jira_key.unwrap_or_default(),
        pap_key: record.pap_key.unwrap_or_default(),
        estimate_days: record
            .estimate_days
            .map(|value| value.to_string())
            .unwrap_or_default(),
        owner_id: record
            .owner_id
            .map(|value| value.to_string())
            .unwrap_or_default(),
        release_id: record
            .release_id
            .map(|value| value.to_string())
            .unwrap_or_default(),
        milestone_id: record
            .milestone_id
            .map(|value| value.to_string())
            .unwrap_or_default(),
        color: record.color.unwrap_or_default(),
        progress: record.progress.to_string(),
        ..DeliverableFields::default()
    })
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let fields = edit_fields(&state, id).await?;
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::OK,
        fields,
        Some(id),
        Errors::default(),
    )
    .await
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(fields): Form<DeliverableFields>,
) -> Result<Response, AppError> {
    let exists: bool =
        sqlx::query_scalar("select exists (select 1 from deliverables where id = $1)")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    if !exists {
        return Err(AppError::NotFound);
    }
    let mut errors = Errors::default();
    let title = errors.check(
        "title",
        forms::required_text(&fields.title, "El título", 300),
    );
    let story = errors.check("jira_key", story_key(&fields.jira_key));
    if story_taken(&state.pool, &story, id).await? {
        errors.add("jira_key", "Esa historia ya está registrada".to_string());
    }
    let pap = errors.check("pap_key", pap_key(&fields.pap_key));
    let estimate = errors.check("estimate_days", estimate(&fields.estimate_days));
    let owner = errors.check("owner_id", forms::opt_id(&fields.owner_id));
    let release = errors.check("release_id", forms::opt_id(&fields.release_id));
    let milestone = errors.check("milestone_id", forms::opt_id(&fields.milestone_id));
    let color = errors.check("color", forms::opt_color(&fields.color));
    let progress = errors.check("progress", parse_progress(&fields.progress));
    if let (
        Some(title),
        Some(story),
        Some(pap),
        Some(estimate),
        Some(owner),
        Some(release),
        Some(milestone),
        Some(color),
        Some(progress),
    ) = (
        title, story, pap, estimate, owner, release, milestone, color, progress,
    ) {
        sqlx::query(
            "update deliverables
             set title = $2, jira_key = $3, pap_key = $4, estimate_days = $5::text::numeric,
                 owner_id = $6, release_id = $7, color = $8, milestone_id = $9, progress = $10
             where id = $1",
        )
        .bind(id)
        .bind(title)
        .bind(story)
        .bind(pap)
        .bind(estimate)
        .bind(owner)
        .bind(release)
        .bind(color)
        .bind(milestone)
        .bind(progress)
        .execute(&state.pool)
        .await?;
        return Ok(ui::saved(htmx, "Entregable actualizado", &detail_href(id)));
    }
    render_form(
        &state,
        &user,
        htmx,
        StatusCode::UNPROCESSABLE_ENTITY,
        fields,
        Some(id),
        errors,
    )
    .await
}

async fn status_target(pool: &PgPool, user: &CurrentUser, id: i64) -> Result<String, AppError> {
    let row: Option<(Option<i64>, String)> =
        sqlx::query_as("select owner_id, status from deliverables where id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let (owner, status) = row.ok_or(AppError::NotFound)?;
    if user.role == Role::Dev && owner != Some(user.id) {
        return Err(AppError::NotFound);
    }
    Ok(status)
}

pub async fn status_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let current = status_target(&state.pool, &user, id).await?;
    let dialog = StatusDialog {
        id,
        statuses: status_choices(Some(&current), user.role == Role::Tl),
        errors: Errors::default(),
    };
    ui::dialog(htmx, user.nav(), "Cambiar estado", StatusCode::OK, &dialog)
}

pub async fn update_status(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<StatusForm>,
) -> Result<Response, AppError> {
    let current = status_target(&state.pool, &user, id).await?;
    let mut errors = Errors::default();
    if let Some(status) = errors.check("status", known_status(&form.status)) {
        if user.role == Role::Dev && status == "cancelled" {
            return Err(AppError::Forbidden);
        }
        sqlx::query(
            "update deliverables
             set status = $2,
                 delivered_on = case when $2 = 'delivered' then coalesce(delivered_on, current_date) end
             where id = $1",
        )
        .bind(id)
        .bind(status)
        .execute(&state.pool)
        .await?;
        return Ok(ui::saved(htmx, "Estado actualizado", &detail_href(id)));
    }
    let dialog = StatusDialog {
        id,
        statuses: status_choices(Some(&current), user.role == Role::Tl),
        errors,
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Cambiar estado",
        StatusCode::UNPROCESSABLE_ENTITY,
        &dialog,
    )
}

async fn progress_target(
    pool: &PgPool,
    user: &CurrentUser,
    id: i64,
) -> Result<(String, i16), AppError> {
    let row: Option<(Option<i64>, String, i16)> =
        sqlx::query_as("select owner_id, status, progress from deliverables where id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let (owner, status, progress) = row.ok_or(AppError::NotFound)?;
    if user.role == Role::Dev && owner != Some(user.id) {
        return Err(AppError::NotFound);
    }
    Ok((status, progress))
}

pub async fn progress_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let (status, progress) = progress_target(&state.pool, &user, id).await?;
    if !cancellable(&status) {
        return Err(AppError::Conflict(
            "Este entregable ya no admite cambios de avance".to_string(),
        ));
    }
    let dialog = ProgressDialog {
        id,
        progress: progress.to_string(),
        errors: Errors::default(),
    };
    ui::dialog(htmx, user.nav(), "Cambiar avance", StatusCode::OK, &dialog)
}

pub async fn update_progress(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<ProgressForm>,
) -> Result<Response, AppError> {
    let (status, _) = progress_target(&state.pool, &user, id).await?;
    if !cancellable(&status) {
        return Err(AppError::Conflict(
            "Este entregable ya no admite cambios de avance".to_string(),
        ));
    }
    let mut errors = Errors::default();
    if let Some(progress) = errors.check("progress", parse_progress(&form.progress)) {
        sqlx::query("update deliverables set progress = $2 where id = $1")
            .bind(id)
            .bind(progress)
            .execute(&state.pool)
            .await?;
        return Ok(ui::saved(htmx, "Avance actualizado", &detail_href(id)));
    }
    let dialog = ProgressDialog {
        id,
        progress: form.progress,
        errors,
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Cambiar avance",
        StatusCode::UNPROCESSABLE_ENTITY,
        &dialog,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let row: Option<(String, String)> =
        sqlx::query_as("select title, status from deliverables where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let (title, status) = row.ok_or(AppError::NotFound)?;
    let mut confirm = ui::confirm_for(
        format!("¿Cancelar «{title}»?"),
        "El entregable pasa a Cancelado y se conserva con todo su historial de fechas. Sale del calendario.".to_string(),
        format!("/deliverables/{id}/delete"),
        "Cancelar entregable",
        "/deliverables",
    );
    if !cancellable(&status) {
        confirm.notice_only = true;
        confirm.title = format!("«{title}» no se puede cancelar");
        confirm.message = if status == "delivered" {
            "Ya fue entregado y se conserva en el historial.".to_string()
        } else {
            "Ya está cancelado.".to_string()
        };
    }
    ui::dialog(
        htmx,
        user.nav(),
        "Cancelar entregable",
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
    let status: Option<String> =
        sqlx::query_scalar("select status from deliverables where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let status = status.ok_or(AppError::NotFound)?;
    if !cancellable(&status) {
        return Err(AppError::Conflict(
            "Este entregable no se puede cancelar".to_string(),
        ));
    }
    sqlx::query("update deliverables set status = 'cancelled' where id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(ui::saved(htmx, "Entregable cancelado", &detail_href(id)))
}

fn dates_dialog(proposal: bool, id: i64, errors: Errors, form: &DatesForm) -> DatesDialog {
    let selected = if form.field.is_empty() {
        None
    } else {
        Some(form.field.as_str())
    };
    DatesDialog {
        action: if proposal {
            format!("/deliverables/{id}/date-requests")
        } else {
            format!("/deliverables/{id}/dates")
        },
        cancel_href: detail_href(id),
        title: if proposal {
            "Proponer un cambio de fecha"
        } else {
            "Cambiar una fecha"
        },
        submit_label: if proposal {
            "Enviar propuesta"
        } else {
            "Cambiar fecha"
        },
        fields: [DateField::Committed, DateField::Internal]
            .into_iter()
            .map(|field| {
                choice(
                    field.as_str(),
                    field.label(),
                    selected == Some(field.as_str()),
                )
            })
            .collect(),
        categories: category_choices(
            Some(&form.reason_category)
                .filter(|value| !value.is_empty())
                .map(String::as_str),
        ),
        new_date: form.new_date.clone(),
        reason_note: form.reason_note.clone(),
        errors,
    }
}

pub async fn dates_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let owner: Option<Option<i64>> =
        sqlx::query_scalar("select owner_id from deliverables where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let owner = owner.ok_or(AppError::NotFound)?;
    let proposal = user.role == Role::Dev;
    if proposal && owner != Some(user.id) {
        return Err(AppError::NotFound);
    }
    let dialog = dates_dialog(proposal, id, Errors::default(), &DatesForm::default());
    ui::dialog(htmx, user.nav(), dialog.title, StatusCode::OK, &dialog)
}

pub async fn change_dates(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<DatesForm>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let field = errors.check("field", DateField::parse(&form.field));
    let new_date = errors.check("new_date", forms::parse_date(&form.new_date));
    if let (Some(field), Some(new_date)) = (field, new_date) {
        let mut tx = state.pool.begin().await?;
        let (committed, internal) = current_dates(&mut tx, id).await?;
        let old = match field {
            DateField::Committed => committed,
            DateField::Internal => internal,
        };
        let category_ok = old.is_none()
            || errors
                .check(
                    "reason_category",
                    ReasonCategory::parse(&form.reason_category),
                )
                .is_some();
        let reason = if category_ok {
            errors.check(
                "reason_note",
                reason_for(old, &form.reason_category, &form.reason_note),
            )
        } else {
            None
        };
        if let Some(reason) = reason {
            let applied = apply_date_change(&mut tx, id, field, new_date, reason, user.id).await;
            match applied {
                Ok(_) => {
                    tx.commit().await?;
                    return Ok(ui::saved(htmx, "Fecha actualizada", &detail_href(id)));
                }
                Err(AppError::Validation(message)) => errors.set_general(message),
                Err(error) => return Err(error),
            }
        }
    }
    let dialog = dates_dialog(false, id, errors, &form);
    ui::dialog(
        htmx,
        user.nav(),
        dialog.title,
        StatusCode::UNPROCESSABLE_ENTITY,
        &dialog,
    )
}

pub async fn create_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<DevOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<DatesForm>,
) -> Result<Response, AppError> {
    let row: Option<(Option<i64>, Option<Date>, Option<Date>)> = sqlx::query_as(
        "select owner_id, committed_date, internal_date from deliverables where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let (owner, committed, internal) = row.ok_or(AppError::NotFound)?;
    if owner != Some(user.id) {
        return Err(AppError::NotFound);
    }
    let mut errors = Errors::default();
    let field = errors.check("field", DateField::parse(&form.field));
    let new_date = errors.check("new_date", forms::parse_date(&form.new_date));
    let category = errors.check(
        "reason_category",
        ReasonCategory::parse(&form.reason_category),
    );
    let note = errors.check(
        "reason_note",
        forms::required_text(&form.reason_note, "La nota", MAX_NOTE),
    );
    if let (Some(field), Some(new_date), Some(category), Some(note)) =
        (field, new_date, category, note)
    {
        let old = match field {
            DateField::Committed => committed,
            DateField::Internal => internal,
        };
        if old == Some(new_date) {
            errors.add(
                "new_date",
                "La fecha propuesta es igual a la actual".to_string(),
            );
        } else {
            let inserted = sqlx::query(
                "insert into date_change_requests
                    (deliverable_id, field, old_date, new_date, source, reason_category, reason_note, requested_by)
                 values ($1, $2, $3, $4, 'dev', $5, $6, $7)",
            )
            .bind(id)
            .bind(field.as_str())
            .bind(old)
            .bind(new_date)
            .bind(category.as_str())
            .bind(note)
            .bind(user.id)
            .execute(&state.pool)
            .await
            .map_err(AppError::from);
            match inserted {
                Ok(_) => return Ok(ui::saved(htmx, "Propuesta enviada", &detail_href(id))),
                Err(AppError::Validation(message)) => errors.set_general(message),
                Err(error) => return Err(error),
            }
        }
    }
    let dialog = dates_dialog(true, id, errors, &form);
    ui::dialog(
        htmx,
        user.nav(),
        dialog.title,
        StatusCode::UNPROCESSABLE_ENTITY,
        &dialog,
    )
}

async fn history(
    pool: &PgPool,
    dates: Dates,
    id: i64,
    only_internal: bool,
) -> Result<Vec<HistoryRow>, AppError> {
    let records: Vec<HistoryRecord> = sqlx::query_as(
        "select c.changed_at::date as changed_on, c.field, c.old_date, c.new_date,
            c.reason_category, c.reason_note, c.source, u.name as author
         from date_changes c left join users u on u.id = c.changed_by
         where c.deliverable_id = $1 and (not $2 or c.field = 'internal')
         order by c.id desc",
    )
    .bind(id)
    .bind(only_internal)
    .fetch_all(pool)
    .await?;
    Ok(records
        .into_iter()
        .map(|record| HistoryRow {
            when: dates.day(record.changed_on),
            field_label: DateField::parse(&record.field).map_or("", DateField::label),
            old: record.old_date.map(|date| dates.day(date)),
            new: dates.day(record.new_date),
            category: category_label(&record.reason_category),
            note: record.reason_note,
            author: record.author.unwrap_or_else(|| {
                if record.source == "jira" {
                    "Importado".to_string()
                } else {
                    String::new()
                }
            }),
        })
        .collect())
}

pub async fn detail(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Path(id): Path<i64>,
) -> Result<DetailPage, AppError> {
    let record: Option<DetailRecord> = sqlx::query_as(
        "select d.title, d.jira_key, d.pap_key, d.release_id, r.name as release,
            d.milestone_id, m.title as milestone, d.owner_id, u.name as owner, d.estimate_days::float8 as estimate_days,
            d.committed_date, d.internal_date, committed_original(d.id) as original_committed,
            d.delivered_on, d.status, d.progress
         from deliverables d
         left join users u on u.id = d.owner_id
         left join releases r on r.id = d.release_id
         left join milestones m on m.id = d.milestone_id
         where d.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let record = record.ok_or(AppError::NotFound)?;
    let is_dev = user.role == Role::Dev;
    let is_owner = record.owner_id == Some(user.id);
    if is_dev && !is_owner {
        return Err(AppError::NotFound);
    }
    let dates = Dates::load(&state.pool).await?;
    let requests: Vec<RequestRecord> = sqlx::query_as(concat!(
        request_select!(),
        " where r.deliverable_id = $1 and r.status = 'pending' order by r.id"
    ))
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let is_tl = user.role == Role::Tl;
    Ok(DetailPage {
        nav: user.nav(),
        id,
        status_label: status_label(&record.status),
        status_tone: status_tone(&record.status),
        committed: date_cell(dates, record.committed_date, record.original_committed),
        internal: date_cell(dates, record.internal_date, None),
        show_committed: !is_dev,
        delivered: record.delivered_on.map(|date| dates.day(date)),
        progress: progress_cell(record.progress, None),
        estimate: record
            .estimate_days
            .map(|value| crate::absences::round2(value).to_string()),
        release: record.release_id.zip(record.release),
        milestone: if is_dev {
            None
        } else {
            record.milestone_id.zip(record.milestone)
        },
        is_tl,
        can_propose: user.role == Role::Dev && is_owner,
        can_set_status: (is_tl || (user.role == Role::Dev && is_owner)),
        can_set_progress: (is_tl || (user.role == Role::Dev && is_owner))
            && cancellable(&record.status),
        can_cancel: is_tl && cancellable(&record.status),
        history: history(&state.pool, dates, id, is_dev).await?,
        requests: requests
            .into_iter()
            .map(|request| {
                let mut line = request_line(dates, request);
                if is_dev && line.is_committed {
                    line.current = None;
                }
                line
            })
            .collect(),
        title: record.title,
        jira_key: record.jira_key,
        owner: record.owner,
        pap_key: record.pap_key,
    })
}

pub async fn requests_inbox(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<RequestsPage, AppError> {
    let dates = Dates::load(&state.pool).await?;
    let records: Vec<RequestRecord> = sqlx::query_as(concat!(
        request_select!(),
        " where r.status = 'pending' order by r.created_at, r.id"
    ))
    .fetch_all(&state.pool)
    .await?;
    Ok(RequestsPage {
        nav: user.nav(),
        rows: records
            .into_iter()
            .map(|record| request_line(dates, record))
            .collect(),
    })
}

async fn pending_request(pool: &PgPool, id: i64) -> Result<RequestLine, AppError> {
    let dates = Dates::load(pool).await?;
    let record: Option<RequestRecord> = sqlx::query_as(concat!(
        request_select!(),
        " where r.id = $1 and r.status = 'pending'"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    record
        .map(|record| request_line(dates, record))
        .ok_or(AppError::NotFound)
}

pub async fn approve_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let dialog = ApproveDialog {
        row: pending_request(&state.pool, id).await?,
        internal_date: String::new(),
        errors: Errors::default(),
    };
    ui::dialog(
        htmx,
        user.nav(),
        "Aprobar cambio de fecha",
        StatusCode::OK,
        &dialog,
    )
}

async fn approve_in_tx(
    state: &AppState,
    user: &CurrentUser,
    id: i64,
    form: &ApproveForm,
) -> Result<(), AppError> {
    let mut tx = state.pool.begin().await?;
    let request: Option<(i64, String, Date, String)> = sqlx::query_as(
        "select deliverable_id, field, new_date, status from date_change_requests
         where id = $1 for update",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (deliverable_id, field, new_date, status) = request.ok_or(AppError::NotFound)?;
    if status != "pending" {
        return Err(AppError::Conflict(
            "La solicitud ya fue resuelta".to_string(),
        ));
    }
    let field = DateField::parse(&field)?;
    let (committed, internal) = current_dates(&mut tx, deliverable_id).await?;
    let old = match field {
        DateField::Committed => committed,
        DateField::Internal => internal,
    };
    let reason = reason_for(old, &form.reason_category, &form.reason_note)?;
    let extra_internal = match field {
        DateField::Committed => forms::opt_date(&form.internal_date)?,
        DateField::Internal => None,
    }
    .filter(|date| Some(*date) != internal);
    let extra = extra_internal
        .map(|date| {
            reason_for(internal, &form.reason_category, &form.reason_note).map(|r| (date, r))
        })
        .transpose()?;
    let internal_first = internal.is_some_and(|current| new_date < current);
    let (before, after) = if internal_first {
        (extra, None)
    } else {
        (None, extra)
    };

    if let Some((date, extra_reason)) = before {
        apply_date_change(
            &mut tx,
            deliverable_id,
            DateField::Internal,
            date,
            extra_reason,
            user.id,
        )
        .await?;
    }
    let change_id =
        apply_date_change(&mut tx, deliverable_id, field, new_date, reason, user.id).await?;
    if let Some((date, extra_reason)) = after {
        apply_date_change(
            &mut tx,
            deliverable_id,
            DateField::Internal,
            date,
            extra_reason,
            user.id,
        )
        .await?;
    }
    sqlx::query(
        "update date_change_requests
         set status = 'approved', resolved_by = $2, resolved_at = now(), date_change_id = $3
         where id = $1",
    )
    .bind(id)
    .bind(user.id)
    .bind(change_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn approve_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<ApproveForm>,
) -> Result<Response, AppError> {
    match approve_in_tx(&state, &user, id, &form).await {
        Ok(()) => Ok(ui::saved(
            htmx,
            "Cambio de fecha aprobado",
            "/date-requests",
        )),
        Err(AppError::Validation(message)) => {
            let mut errors = Errors::default();
            errors.set_general(message);
            let mut row = pending_request(&state.pool, id).await?;
            row.categories = category_choices(
                Some(&form.reason_category)
                    .filter(|v| !v.is_empty())
                    .map(String::as_str),
            );
            row.note = form.reason_note.clone();
            let dialog = ApproveDialog {
                row,
                internal_date: form.internal_date,
                errors,
            };
            ui::dialog(
                htmx,
                user.nav(),
                "Aprobar cambio de fecha",
                StatusCode::UNPROCESSABLE_ENTITY,
                &dialog,
            )
        }
        Err(error) => Err(error),
    }
}

pub async fn dismiss_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let row = pending_request(&state.pool, id).await?;
    let confirm = ui::confirm_for(
        "¿Descartar este cambio de fecha?".to_string(),
        format!(
            "«{}»: {} no cambia y la propuesta queda descartada.",
            row.title, row.field_label
        ),
        format!("/date-requests/{id}/dismiss"),
        "Descartar",
        "/date-requests",
    );
    ui::dialog(
        htmx,
        user.nav(),
        "Descartar cambio de fecha",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn dismiss_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let updated = sqlx::query(
        "update date_change_requests
         set status = 'dismissed', resolved_by = $2, resolved_at = now()
         where id = $1 and status = 'pending'",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    if updated.rows_affected() == 0 {
        let exists: bool =
            sqlx::query_scalar("select exists (select 1 from date_change_requests where id = $1)")
                .bind(id)
                .fetch_one(&state.pool)
                .await?;
        return Err(if exists {
            AppError::Conflict("La solicitud ya fue resuelta".to_string())
        } else {
            AppError::NotFound
        });
    }
    Ok(ui::saved(htmx, "Propuesta descartada", "/date-requests"))
}
