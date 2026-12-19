use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::{FromRow, PgConnection, PgPool};
use time::Date;

use crate::auth::{AnyRole, Auth, DevOnly, Nav, Role, TlOnly, TlOrDev};
use crate::calendar::Dates;
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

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
pub enum ChangeSource {
    Portal,
    Jira,
}

impl ChangeSource {
    fn as_str(self) -> &'static str {
        match self {
            ChangeSource::Portal => "portal",
            ChangeSource::Jira => "jira",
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
    const ALL: [ReasonCategory; 5] = [
        ReasonCategory::Scope,
        ReasonCategory::ExternalDependency,
        ReasonCategory::Estimation,
        ReasonCategory::Absence,
        ReasonCategory::Bug,
    ];

    fn as_str(self) -> &'static str {
        match self {
            ReasonCategory::Scope => "scope",
            ReasonCategory::ExternalDependency => "external_dependency",
            ReasonCategory::Estimation => "estimation",
            ReasonCategory::Absence => "absence",
            ReasonCategory::Bug => "bug",
        }
    }

    fn label(self) -> &'static str {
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
    source: ChangeSource,
    changed_by: Option<i64>,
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
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         returning id",
    )
    .bind(deliverable_id)
    .bind(field.as_str())
    .bind(old)
    .bind(new_date)
    .bind(category)
    .bind(note)
    .bind(source.as_str())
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

pub struct Choice {
    value: String,
    label: String,
    selected: bool,
}

fn choice(value: impl ToString, label: impl ToString, selected: bool) -> Choice {
    Choice {
        value: value.to_string(),
        label: label.to_string(),
        selected,
    }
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

fn field_choices() -> Vec<Choice> {
    [DateField::Committed, DateField::Internal]
        .into_iter()
        .map(|field| choice(field.as_str(), field.label(), false))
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

pub struct ListRow {
    id: i64,
    title: String,
    jira_key: Option<String>,
    status_label: &'static str,
    status_tone: &'static str,
    owner: Option<String>,
    release: Option<String>,
    committed: DateCell,
    internal: DateCell,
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
    from_jira: bool,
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
    rows: Vec<ListRow>,
    owners: Vec<Choice>,
    releases: Vec<Choice>,
    statuses: Vec<Choice>,
}

#[derive(Template, WebTemplate)]
#[template(path = "deliverables/_table.html")]
pub struct TablePartial {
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
    pap_key: Option<String>,
    estimate: Option<String>,
    committed: DateCell,
    internal: DateCell,
    delivered: Option<String>,
    jira_status: Option<String>,
    jira_due: Option<String>,
    jira_parent: Option<String>,
    jira_synced: Option<String>,
    is_tl: bool,
    can_propose: bool,
    can_set_status: bool,
    history: Vec<HistoryRow>,
    requests: Vec<RequestLine>,
    field_choices: Vec<Choice>,
    categories: Vec<Choice>,
    statuses: Vec<Choice>,
}

#[derive(Template, WebTemplate)]
#[template(path = "deliverables/form.html")]
pub struct FormPage {
    nav: Option<Nav>,
    editing: bool,
    jira_linked: bool,
    id: i64,
    title: String,
    pap_key: String,
    estimate: String,
    owners: Vec<Choice>,
    releases: Vec<Choice>,
    statuses: Vec<Choice>,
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
    status: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateForm {
    title: String,
    pap_key: String,
    estimate_days: String,
    owner_id: String,
    release_id: String,
    status: String,
    committed_date: String,
    internal_date: String,
}

#[derive(Deserialize)]
pub struct UpdateForm {
    #[serde(default)]
    title: String,
    #[serde(default)]
    pap_key: String,
    #[serde(default)]
    estimate_days: String,
    #[serde(default)]
    owner_id: String,
    #[serde(default)]
    release_id: String,
}

#[derive(Deserialize)]
pub struct StatusForm {
    status: String,
}

#[derive(Deserialize)]
pub struct DatesForm {
    field: String,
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
}

#[derive(FromRow)]
struct DetailRecord {
    title: String,
    jira_key: Option<String>,
    jira_status: Option<String>,
    jira_due_date: Option<Date>,
    jira_parent_key: Option<String>,
    jira_synced: Option<Date>,
    pap_key: Option<String>,
    release_id: Option<i64>,
    release: Option<String>,
    owner_id: Option<i64>,
    owner: Option<String>,
    estimate_days: Option<f64>,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    original_committed: Option<Date>,
    delivered_on: Option<Date>,
    status: String,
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
    source: String,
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
        from_jira: record.source == "jira",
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
        r.new_date, r.source, r.reason_category, r.reason_note, u.name as requester,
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

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Response, AppError> {
    let owner = parse_filter(&query.owner)?;
    let release = parse_filter(&query.release)?;
    let status = query.status.as_deref().filter(|value| !value.is_empty());
    if let Some(value) = status
        && !STATUSES.iter().any(|(known, _, _)| *known == value)
    {
        return Err(AppError::Validation("El estado no es válido".to_string()));
    }
    let dates = Dates::load(&state.pool).await?;
    let records: Vec<ListRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, d.status, u.name as owner, r.name as release,
            d.committed_date, d.internal_date, committed_original(d.id) as original_committed
         from deliverables d
         left join users u on u.id = d.owner_id
         left join releases r on r.id = d.release_id
         where ($1::bigint is null or d.owner_id = $1)
           and ($2::bigint is null or d.release_id = $2)
           and ($3::text is null or d.status = $3)
         order by d.status in ('delivered', 'cancelled'), d.committed_date nulls last, d.id",
    )
    .bind(owner)
    .bind(release)
    .bind(status)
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
            title: record.title,
            jira_key: record.jira_key,
            owner: record.owner,
            release: record.release,
        })
        .collect();
    if headers.contains_key("hx-request") {
        return Ok(TablePartial { rows }.into_response());
    }
    Ok(ListPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        rows,
        owners: owner_choices(&state.pool, owner).await?,
        releases: release_choices(&state.pool, release).await?,
        statuses: status_choices(status, true),
    }
    .into_response())
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<FormPage, AppError> {
    Ok(FormPage {
        nav: user.nav(),
        editing: false,
        jira_linked: false,
        id: 0,
        title: String::new(),
        pap_key: String::new(),
        estimate: String::new(),
        owners: owner_choices(&state.pool, None).await?,
        releases: release_choices(&state.pool, None).await?,
        statuses: status_choices(Some("todo"), true),
    })
}

fn pap_key(value: &str) -> Result<Option<String>, AppError> {
    match forms::opt_text(value) {
        Some(key) if !forms::is_issue_key(&key) => Err(AppError::Validation(
            "La clave PAP no es válida, usa el formato PAP-123".to_string(),
        )),
        other => Ok(other),
    }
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

fn known_status(value: &str) -> Result<&str, AppError> {
    STATUSES
        .iter()
        .find(|(known, _, _)| *known == value)
        .map(|(known, _, _)| *known)
        .ok_or_else(|| AppError::Validation("El estado no es válido".to_string()))
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Form(form): Form<CreateForm>,
) -> Result<Redirect, AppError> {
    let title = forms::required_text(&form.title, "El título", 300)?;
    let pap = pap_key(&form.pap_key)?;
    let estimate = estimate(&form.estimate_days)?;
    let owner = forms::opt_id(&form.owner_id)?;
    let release = forms::opt_id(&form.release_id)?;
    let status = known_status(&form.status)?;
    let committed = forms::opt_date(&form.committed_date)?;
    let internal = forms::opt_date(&form.internal_date)?;
    if let (Some(committed), Some(internal)) = (committed, internal)
        && internal > committed
    {
        return Err(AppError::Validation(
            "La fecha interna no puede ser posterior a la comprometida".to_string(),
        ));
    }
    let mut tx = state.pool.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "insert into deliverables (title, pap_key, estimate_days, owner_id, release_id, status, delivered_on)
         values ($1, $2, $3::text::numeric, $4, $5, $6, case when $6 = 'delivered' then current_date end)
         returning id",
    )
    .bind(title)
    .bind(pap)
    .bind(estimate)
    .bind(owner)
    .bind(release)
    .bind(status)
    .fetch_one(&mut *tx)
    .await?;
    for (field, date) in [
        (DateField::Committed, committed),
        (DateField::Internal, internal),
    ] {
        if let Some(date) = date {
            apply_date_change(
                &mut tx,
                id,
                field,
                date,
                Reason::Initial,
                ChangeSource::Portal,
                Some(user.id),
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(Redirect::to(&format!("/deliverables/{id}")))
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<FormPage, AppError> {
    let record: Option<EditRecord> = sqlx::query_as(
        "select title, jira_key, pap_key, estimate_days::float8 as estimate_days, owner_id, release_id
         from deliverables where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let record = record.ok_or(AppError::NotFound)?;
    Ok(FormPage {
        nav: user.nav(),
        editing: true,
        jira_linked: record.jira_key.is_some(),
        id,
        title: record.title,
        pap_key: record.pap_key.unwrap_or_default(),
        estimate: record
            .estimate_days
            .map(|value| value.to_string())
            .unwrap_or_default(),
        owners: owner_choices(&state.pool, record.owner_id).await?,
        releases: release_choices(&state.pool, record.release_id).await?,
        statuses: Vec::new(),
    })
}

pub async fn update(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<UpdateForm>,
) -> Result<Redirect, AppError> {
    let jira_key: Option<Option<String>> =
        sqlx::query_scalar("select jira_key from deliverables where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let jira_key = jira_key.ok_or(AppError::NotFound)?;
    let pap = pap_key(&form.pap_key)?;
    let estimate = estimate(&form.estimate_days)?;
    if jira_key.is_some() {
        sqlx::query(
            "update deliverables set pap_key = $2, estimate_days = $3::text::numeric where id = $1",
        )
        .bind(id)
        .bind(pap)
        .bind(estimate)
        .execute(&state.pool)
        .await?;
    } else {
        let title = forms::required_text(&form.title, "El título", 300)?;
        sqlx::query(
            "update deliverables
             set title = $2, pap_key = $3, estimate_days = $4::text::numeric, owner_id = $5, release_id = $6
             where id = $1",
        )
        .bind(id)
        .bind(title)
        .bind(pap)
        .bind(estimate)
        .bind(forms::opt_id(&form.owner_id)?)
        .bind(forms::opt_id(&form.release_id)?)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/deliverables/{id}")))
}

pub async fn update_status(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOrDev>,
    Path(id): Path<i64>,
    Form(form): Form<StatusForm>,
) -> Result<Redirect, AppError> {
    let row: Option<(Option<String>, Option<i64>)> =
        sqlx::query_as("select jira_key, owner_id from deliverables where id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let (jira_key, owner) = row.ok_or(AppError::NotFound)?;
    let status = known_status(&form.status)?;
    if user.role == Role::Dev && (owner != Some(user.id) || status == "cancelled") {
        return Err(AppError::Forbidden);
    }
    if jira_key.is_some() {
        return Err(AppError::Conflict(
            "El estado de un entregable de Jira se sincroniza desde Jira".to_string(),
        ));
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
    Ok(Redirect::to(&format!("/deliverables/{id}")))
}

pub async fn change_dates(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<DatesForm>,
) -> Result<Redirect, AppError> {
    let field = DateField::parse(&form.field)?;
    let new_date = forms::parse_date(&form.new_date)?;
    let mut tx = state.pool.begin().await?;
    let (committed, internal) = current_dates(&mut tx, id).await?;
    let old = match field {
        DateField::Committed => committed,
        DateField::Internal => internal,
    };
    let reason = reason_for(old, &form.reason_category, &form.reason_note)?;
    apply_date_change(
        &mut tx,
        id,
        field,
        new_date,
        reason,
        ChangeSource::Portal,
        Some(user.id),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/deliverables/{id}")))
}

pub async fn create_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<DevOnly>,
    Path(id): Path<i64>,
    Form(form): Form<DatesForm>,
) -> Result<Redirect, AppError> {
    let row: Option<(Option<i64>, Option<Date>, Option<Date>)> = sqlx::query_as(
        "select owner_id, committed_date, internal_date from deliverables where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let (owner, committed, internal) = row.ok_or(AppError::NotFound)?;
    if owner != Some(user.id) {
        return Err(AppError::Forbidden);
    }
    let field = DateField::parse(&form.field)?;
    let new_date = forms::parse_date(&form.new_date)?;
    let old = match field {
        DateField::Committed => committed,
        DateField::Internal => internal,
    };
    if old == Some(new_date) {
        return Err(AppError::Validation(
            "La fecha propuesta es igual a la actual".to_string(),
        ));
    }
    let category = ReasonCategory::parse(&form.reason_category)?;
    let note = forms::required_text(&form.reason_note, "La nota", MAX_NOTE)?;
    sqlx::query(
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
    .await?;
    Ok(Redirect::to(&format!("/deliverables/{id}")))
}

async fn history(pool: &PgPool, dates: Dates, id: i64) -> Result<Vec<HistoryRow>, AppError> {
    let records: Vec<HistoryRecord> = sqlx::query_as(
        "select c.changed_at::date as changed_on, c.field, c.old_date, c.new_date,
            c.reason_category, c.reason_note, c.source, u.name as author
         from date_changes c left join users u on u.id = c.changed_by
         where c.deliverable_id = $1
         order by c.id desc",
    )
    .bind(id)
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
                    "Jira".to_string()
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
        "select d.title, d.jira_key, d.jira_status, d.jira_due_date, d.jira_parent_key,
            d.jira_synced_at::date as jira_synced, d.pap_key, d.release_id, r.name as release,
            d.owner_id, u.name as owner, d.estimate_days::float8 as estimate_days,
            d.committed_date, d.internal_date, committed_original(d.id) as original_committed,
            d.delivered_on, d.status
         from deliverables d
         left join users u on u.id = d.owner_id
         left join releases r on r.id = d.release_id
         where d.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let record = record.ok_or(AppError::NotFound)?;
    let dates = Dates::load(&state.pool).await?;
    let requests: Vec<RequestRecord> = sqlx::query_as(concat!(
        request_select!(),
        " where r.deliverable_id = $1 and r.status = 'pending' order by r.id"
    ))
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let is_tl = user.role == Role::Tl;
    let is_owner = record.owner_id == Some(user.id);
    let has_jira = record.jira_key.is_some();
    Ok(DetailPage {
        nav: user.nav(),
        id,
        status_label: status_label(&record.status),
        status_tone: status_tone(&record.status),
        committed: date_cell(dates, record.committed_date, record.original_committed),
        internal: date_cell(dates, record.internal_date, None),
        delivered: record.delivered_on.map(|date| dates.day(date)),
        jira_due: record.jira_due_date.map(|date| dates.day(date)),
        jira_synced: record.jira_synced.map(|date| dates.day(date)),
        estimate: record
            .estimate_days
            .map(|value| crate::absences::round2(value).to_string()),
        release: record.release_id.zip(record.release),
        is_tl,
        can_propose: user.role == Role::Dev && is_owner,
        can_set_status: !has_jira && (is_tl || (user.role == Role::Dev && is_owner)),
        history: history(&state.pool, dates, id).await?,
        requests: requests
            .into_iter()
            .map(|request| request_line(dates, request))
            .collect(),
        field_choices: field_choices(),
        categories: category_choices(None),
        statuses: status_choices(Some(&record.status), is_tl),
        title: record.title,
        jira_key: record.jira_key,
        jira_status: record.jira_status,
        jira_parent: record.jira_parent_key,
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

pub async fn approve_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<ApproveForm>,
) -> Result<Redirect, AppError> {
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
            ChangeSource::Portal,
            Some(user.id),
        )
        .await?;
    }
    let change_id = apply_date_change(
        &mut tx,
        deliverable_id,
        field,
        new_date,
        reason,
        ChangeSource::Portal,
        Some(user.id),
    )
    .await?;
    if let Some((date, extra_reason)) = after {
        apply_date_change(
            &mut tx,
            deliverable_id,
            DateField::Internal,
            date,
            extra_reason,
            ChangeSource::Portal,
            Some(user.id),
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
    Ok(Redirect::to("/date-requests"))
}

pub async fn dismiss_request(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<Redirect, AppError> {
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
    Ok(Redirect::to("/date-requests"))
}
