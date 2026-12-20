use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use time::Date;

use crate::auth::{AnyRole, Auth, CurrentUser, Nav, Role};
use crate::calendar::{self, Dates};
use crate::charts::{self, Gantt, GanttSpec};
use crate::deliverables::{self, DateCell, ProgressCell, progress_cell};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Errors, Htmx, choice};

const LIST: &str = "/roadmap";
const DETAIL: &str = "/roadmap/milestones";
const NEXT_MILESTONES: i64 = 5;

const PROGRESS: [(&str, &str); 4] = [
    ("not_started", "Sin empezar"),
    ("in_progress", "En curso"),
    ("done", "Completado"),
    ("external", "Lo entrega un tercero"),
];

#[derive(FromRow)]
pub struct MilestoneRecord {
    pub id: i64,
    pub product: String,
    pub title: String,
    pub epic_code: Option<String>,
    pub start_date: Option<Date>,
    pub dev_end_date: Option<Date>,
    pub previous_dev_end_date: Option<Date>,
    pub qa_end_date: Option<Date>,
    pub progress: String,
    pub description: Option<String>,
    pub approximate: bool,
    pub total: i64,
    pub delivered: i64,
    pub average_progress: f64,
    pub earliest_open_internal: Option<Date>,
    pub earliest_open_committed: Option<Date>,
    pub latest_open_committed: Option<Date>,
    pub latest_late_delivery: Option<Date>,
    pub actual_dev_end: Option<Date>,
}

pub struct Assessment {
    pub tone: &'static str,
    pub label: &'static str,
    pub note: Option<String>,
}

pub struct MilestoneRow {
    id: i64,
    title: String,
    epic: Option<String>,
    approximate: bool,
    start: Option<String>,
    dev_end: Option<String>,
    previous: Option<String>,
    qa_end: Option<String>,
    deliverables: String,
    status: Assessment,
}

pub struct Group {
    product: String,
    gantt: Gantt,
    rows: Vec<MilestoneRow>,
}

pub struct Upcoming {
    pub id: i64,
    pub when: String,
    pub title: String,
    pub detail: String,
    pub previous: Option<String>,
    pub note: Option<String>,
    pub status: Assessment,
}

pub struct LinkedDeliverable {
    id: i64,
    title: String,
    story: Option<String>,
    status_label: &'static str,
    status_tone: &'static str,
    owner: Option<String>,
    progress: ProgressCell,
    internal: DateCell,
    committed: DateCell,
}

#[derive(Template, WebTemplate)]
#[template(path = "roadmap/index.html")]
pub struct IndexPage {
    nav: Option<Nav>,
    is_tl: bool,
    groups: Vec<Group>,
}

#[derive(Template, WebTemplate)]
#[template(path = "roadmap/milestone.html")]
pub struct DetailPage {
    nav: Option<Nav>,
    is_tl: bool,
    row: MilestoneRow,
    product: String,
    description: Option<String>,
    items: Vec<LinkedDeliverable>,
}

#[derive(Template)]
#[template(path = "roadmap/milestone_form.html")]
pub struct MilestoneForm {
    editing: bool,
    id: i64,
    fields: MilestoneFields,
    progress: Vec<Choice>,
    products: Vec<String>,
    errors: Errors,
}

#[derive(Deserialize, Default, Clone)]
pub struct MilestoneFields {
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub epic_code: String,
    #[serde(default)]
    pub start_date: String,
    #[serde(default)]
    pub dev_end_date: String,
    #[serde(default)]
    pub qa_end_date: String,
    #[serde(default)]
    pub progress: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub approximate: String,
}

#[derive(FromRow)]
struct LinkedRecord {
    id: i64,
    title: String,
    jira_key: Option<String>,
    status: String,
    progress: i16,
    owner: Option<String>,
    committed_date: Option<Date>,
    internal_date: Option<Date>,
    original_committed: Option<Date>,
}

macro_rules! milestone_select {
    () => {
        "select m.id, m.product, m.title, m.epic_code, m.start_date, m.dev_end_date,
            m.previous_dev_end_date, m.qa_end_date, m.progress, m.description, m.approximate,
            count(d.id) filter (where d.status <> 'cancelled') as total,
            count(d.id) filter (where d.status = 'delivered') as delivered,
            coalesce(avg(d.progress) filter (where d.status <> 'cancelled'), 0)::float8 as average_progress,
            min(d.internal_date) filter (where d.status not in ('delivered', 'cancelled')) as earliest_open_internal,
            min(d.committed_date) filter (where d.status not in ('delivered', 'cancelled')) as earliest_open_committed,
            max(d.committed_date) filter (where d.status not in ('delivered', 'cancelled')) as latest_open_committed,
            max(d.delivered_on) filter (where d.status = 'delivered' and d.delivered_on > d.committed_date) as latest_late_delivery,
            case when count(d.id) filter (where d.status not in ('delivered', 'cancelled')) = 0
                 then max(d.delivered_on) end as actual_dev_end
         from milestones m left join deliverables d on d.milestone_id = m.id"
    };
}

fn guard(user: &CurrentUser, write: bool) -> Result<(), AppError> {
    match (user.role, write) {
        (Role::Dev, _) => Err(AppError::NotFound),
        (Role::Manager, true) => Err(AppError::Forbidden),
        _ => Ok(()),
    }
}

fn progress_choices(selected: &str) -> Vec<Choice> {
    PROGRESS
        .iter()
        .map(|(value, label)| choice(value, label, *value == selected))
        .collect()
}

fn known_progress(value: &str) -> Result<&str, AppError> {
    PROGRESS
        .iter()
        .find(|(known, _)| *known == value)
        .map(|(known, _)| *known)
        .ok_or_else(|| AppError::Validation("El avance no es válido".to_string()))
}

fn open_count(record: &MilestoneRecord) -> i64 {
    record.total - record.delivered
}

pub fn assess(record: &MilestoneRecord, dates: Dates, today: Date) -> Assessment {
    let verdict = |tone, label, note| Assessment { tone, label, note };
    if record.progress == "external" {
        return verdict("ext", "Externo", None);
    }
    if record.progress == "done" {
        return verdict("done", "Completado", None);
    }
    let open = open_count(record) > 0;
    let plan_end = record.qa_end_date.or(record.dev_end_date);
    let plan_note = plan_end
        .zip(record.earliest_open_committed)
        .map(|(end, deadline)| {
            let phase = if record.qa_end_date.is_some() {
                "QA termina"
            } else {
                "el desarrollo termina"
            };
            format!(
                "{phase} {} · límite {}",
                dates.day(end),
                dates.day(deadline)
            )
        });
    if let (Some(end), Some(deadline)) = (plan_end, record.earliest_open_committed)
        && end > deadline
    {
        return verdict("late", "Se pasa", plan_note);
    }
    if let Some(delivered) = record.latest_late_delivery {
        return verdict(
            "late",
            "Se pasa",
            Some(format!("se entregó tarde el {}", dates.day(delivered))),
        );
    }
    if let Some(deadline) = record.earliest_open_committed
        && deadline < today
    {
        return verdict(
            "late",
            "Se pasa",
            Some(format!("un entregable venció el {}", dates.day(deadline))),
        );
    }
    if open && let Some(reason) = risk_reason(record, today) {
        return verdict("risk", "En riesgo", Some(reason));
    }
    verdict("ok", "A tiempo", plan_note)
}

fn risk_reason(record: &MilestoneRecord, today: Date) -> Option<String> {
    behind_schedule(record, today).or_else(|| {
        record
            .earliest_open_internal
            .filter(|internal| *internal < today)
            .map(|_| "la fecha interna de un entregable ya pasó".to_string())
    })
}

fn behind_schedule(record: &MilestoneRecord, today: Date) -> Option<String> {
    let (start, end) = record.start_date.zip(record.dev_end_date)?;
    if record.total == 0 || today <= start || end <= start {
        return None;
    }
    let elapsed = (today - start).whole_days() as f64 / (end - start).whole_days() as f64;
    let done = record.average_progress / 100.0;
    (done + 0.001 < elapsed).then(|| {
        format!(
            "el avance ({:.0} %) va por debajo del tiempo transcurrido ({:.0} %)",
            record.average_progress,
            elapsed * 100.0
        )
    })
}

fn deliverables_text(record: &MilestoneRecord) -> String {
    match (record.total, record.delivered) {
        (0, _) => "Sin entregables".to_string(),
        (total, delivered) => format!(
            "{:.0} % · {delivered} de {total} entregados",
            record.average_progress
        ),
    }
}

fn row_of(record: &MilestoneRecord, dates: Dates, today: Date) -> MilestoneRow {
    MilestoneRow {
        id: record.id,
        title: record.title.clone(),
        epic: record.epic_code.clone(),
        approximate: record.approximate,
        start: record.start_date.map(|date| dates.day(date)),
        dev_end: record.dev_end_date.map(|date| dates.day(date)),
        previous: record
            .previous_dev_end_date
            .filter(|previous| Some(*previous) != record.dev_end_date)
            .map(|date| dates.day(date)),
        qa_end: record.qa_end_date.map(|date| dates.day(date)),
        deliverables: deliverables_text(record),
        status: assess(record, dates, today),
    }
}

fn gantt_spec(record: &MilestoneRecord, dates: Dates, today: Date) -> GanttSpec {
    let status = assess(record, dates, today);
    let mut parts = vec![record.title.clone()];
    if let Some(start) = record.start_date {
        parts.push(format!("inicio {}", dates.day(start)));
    }
    if let Some(end) = record.dev_end_date {
        parts.push(format!("desarrollo hasta {}", dates.day(end)));
    }
    if let Some(end) = record.qa_end_date {
        parts.push(format!("QA hasta {}", dates.day(end)));
    }
    parts.push(status.label.to_string());
    GanttSpec {
        label: record.title.clone(),
        href: format!("{DETAIL}/{}", record.id),
        start: record.start_date,
        dev_end: record.dev_end_date,
        qa_end: record.qa_end_date,
        marker: record.actual_dev_end.or(record.latest_open_committed),
        tone: status.tone,
        tip: parts.join(" · "),
    }
}

pub async fn records(pool: &PgPool) -> Result<Vec<MilestoneRecord>, AppError> {
    Ok(sqlx::query_as(concat!(
        milestone_select!(),
        " group by m.id order by m.start_date nulls last, m.id"
    ))
    .fetch_all(pool)
    .await?)
}

async fn record(pool: &PgPool, id: i64) -> Result<MilestoneRecord, AppError> {
    let found: Option<MilestoneRecord> = sqlx::query_as(concat!(
        milestone_select!(),
        " where m.id = $1 group by m.id"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    found.ok_or(AppError::NotFound)
}

fn grouped(records: Vec<MilestoneRecord>) -> Vec<(String, Vec<MilestoneRecord>)> {
    let mut groups: Vec<(String, Vec<MilestoneRecord>)> = Vec::new();
    for record in records {
        match groups
            .iter_mut()
            .find(|(product, _)| *product == record.product)
        {
            Some((_, members)) => members.push(record),
            None => groups.push((record.product.clone(), vec![record])),
        }
    }
    groups.sort_by_key(|(_, members)| members.iter().all(|member| member.progress == "done"));
    groups
}

pub async fn upcoming(pool: &PgPool, today: Date) -> Result<Vec<Upcoming>, AppError> {
    let dates = Dates::new(today);
    let found: Vec<MilestoneRecord> = sqlx::query_as(concat!(
        milestone_select!(),
        " where m.dev_end_date >= $1 and m.progress <> 'done'
          group by m.id order by m.dev_end_date, m.id limit $2"
    ))
    .bind(today)
    .bind(NEXT_MILESTONES)
    .fetch_all(pool)
    .await?;
    Ok(found
        .into_iter()
        .map(|record| {
            let status = assess(&record, dates, today);
            let mut detail = Vec::new();
            if let Some(code) = &record.epic_code {
                detail.push(code.clone());
            }
            detail.push(match record.progress.as_str() {
                "external" => "Lo entrega un tercero".to_string(),
                _ if record.total == 0 => "sin empezar".to_string(),
                _ => format!(
                    "{:.0} % · {} de {} entregables listos",
                    record.average_progress, record.delivered, record.total
                ),
            });
            Upcoming {
                id: record.id,
                when: record.dev_end_date.map_or(String::new(), short_day),
                title: record.title.clone(),
                detail: detail.join(" · "),
                previous: record
                    .previous_dev_end_date
                    .filter(|previous| Some(*previous) != record.dev_end_date)
                    .map(|date| dates.day(date)),
                note: status.note.clone().filter(|_| status.tone == "late"),
                status,
            }
        })
        .collect())
}

fn short_day(date: Date) -> String {
    format!("{} {}", date.day(), &calendar::month_name(date)[..3])
}

pub async fn index(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
) -> Result<IndexPage, AppError> {
    guard(&user, false)?;
    let today = calendar::today(&state.pool).await?;
    let dates = Dates::new(today);
    let all = records(&state.pool).await?;
    let specs: Vec<GanttSpec> = all
        .iter()
        .map(|record| gantt_spec(record, dates, today))
        .collect();
    let (from, to) = charts::gantt_range(&specs, today);
    let groups = grouped(all)
        .into_iter()
        .map(|(product, members)| {
            let member_specs: Vec<GanttSpec> = members
                .iter()
                .map(|record| gantt_spec(record, dates, today))
                .collect();
            Group {
                gantt: charts::gantt(&member_specs, from, to, today),
                rows: members
                    .iter()
                    .map(|record| row_of(record, dates, today))
                    .collect(),
                product,
            }
        })
        .collect();
    Ok(IndexPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        groups,
    })
}

pub async fn detail(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Path(id): Path<i64>,
) -> Result<DetailPage, AppError> {
    guard(&user, false)?;
    let found = record(&state.pool, id).await?;
    let today = calendar::today(&state.pool).await?;
    let dates = Dates::new(today);
    let linked: Vec<LinkedRecord> = sqlx::query_as(
        "select d.id, d.title, d.jira_key, d.status, d.progress, u.name as owner, d.committed_date,
            d.internal_date, committed_original(d.id) as original_committed
         from deliverables d left join users u on u.id = d.owner_id
         where d.milestone_id = $1
         order by d.status in ('delivered', 'cancelled'), d.committed_date nulls last, d.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    Ok(DetailPage {
        nav: user.nav(),
        is_tl: user.role == Role::Tl,
        row: row_of(&found, dates, today),
        product: found.product,
        description: found.description,
        items: linked
            .into_iter()
            .map(|item| LinkedDeliverable {
                id: item.id,
                status_label: deliverables::status_label(&item.status),
                status_tone: deliverables::status_tone(&item.status),
                internal: deliverables::date_cell(dates, item.internal_date, None),
                committed: deliverables::date_cell(
                    dates,
                    item.committed_date,
                    item.original_committed,
                ),
                title: item.title,
                story: item.jira_key,
                owner: item.owner,
                progress: progress_cell(item.progress, None),
            })
            .collect(),
    })
}

async fn products(pool: &PgPool) -> Result<Vec<String>, AppError> {
    Ok(
        sqlx::query_scalar("select distinct product from milestones order by product")
            .fetch_all(pool)
            .await?,
    )
}

async fn form_dialog(
    state: &AppState,
    user: &CurrentUser,
    htmx: bool,
    status: StatusCode,
    fields: MilestoneFields,
    editing: Option<i64>,
    errors: Errors,
) -> Result<Response, AppError> {
    let form = MilestoneForm {
        editing: editing.is_some(),
        id: editing.unwrap_or_default(),
        progress: progress_choices(if fields.progress.is_empty() {
            "not_started"
        } else {
            &fields.progress
        }),
        products: products(&state.pool).await?,
        fields,
        errors,
    };
    let title = if editing.is_some() {
        "Editar hito"
    } else {
        "Nuevo hito"
    };
    ui::dialog(htmx, user.nav(), title, status, &form)
}

fn fields_of(record: &MilestoneRecord) -> MilestoneFields {
    let day = |date: Option<Date>| date.map(|date| date.to_string()).unwrap_or_default();
    MilestoneFields {
        product: record.product.clone(),
        title: record.title.clone(),
        epic_code: record.epic_code.clone().unwrap_or_default(),
        start_date: day(record.start_date),
        dev_end_date: day(record.dev_end_date),
        qa_end_date: day(record.qa_end_date),
        progress: record.progress.clone(),
        description: record.description.clone().unwrap_or_default(),
        approximate: if record.approximate {
            "on".to_string()
        } else {
            String::new()
        },
    }
}

struct Valid {
    product: String,
    title: String,
    epic_code: Option<String>,
    start: Option<Date>,
    dev_end: Option<Date>,
    qa_end: Option<Date>,
    progress: String,
    description: Option<String>,
    approximate: bool,
}

fn validate(fields: &MilestoneFields, errors: &mut Errors) -> Option<Valid> {
    let product = errors.check(
        "product",
        forms::required_text(&fields.product, "El producto", 120),
    );
    let title = errors.check(
        "title",
        forms::required_text(&fields.title, "El título", 200),
    );
    let epic = fields.epic_code.trim();
    if epic.chars().count() > 40 {
        errors.add(
            "epic_code",
            "El código admite hasta 40 caracteres".to_string(),
        );
    }
    let start = errors.check("start_date", forms::opt_date(&fields.start_date));
    let dev_end = errors.check("dev_end_date", forms::opt_date(&fields.dev_end_date));
    let qa_end = errors.check("qa_end_date", forms::opt_date(&fields.qa_end_date));
    let progress = errors.check("progress", known_progress(&fields.progress));
    let description = fields.description.trim();
    if description.chars().count() > 1000 {
        errors.add(
            "description",
            "La descripción admite hasta 1000 caracteres".to_string(),
        );
    }
    if let (Some(Some(start)), Some(Some(end))) = (start, dev_end)
        && end < start
    {
        errors.add(
            "dev_end_date",
            "El fin de desarrollo no puede ser anterior al inicio".to_string(),
        );
    }
    if let (Some(Some(end)), Some(Some(qa))) = (dev_end, qa_end)
        && qa < end
    {
        errors.add(
            "qa_end_date",
            "El fin de QA no puede ser anterior al fin de desarrollo".to_string(),
        );
    }
    if !errors.is_empty() {
        return None;
    }
    Some(Valid {
        product: product?,
        title: title?,
        epic_code: forms::opt_text(epic),
        start: start?,
        dev_end: dev_end?,
        qa_end: qa_end?,
        progress: progress?.to_string(),
        description: forms::opt_text(description),
        approximate: fields.approximate == "on",
    })
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    let fields = MilestoneFields {
        progress: "not_started".to_string(),
        approximate: "on".to_string(),
        ..MilestoneFields::default()
    };
    form_dialog(
        &state,
        &user,
        htmx,
        StatusCode::OK,
        fields,
        None,
        Errors::default(),
    )
    .await
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
    Form(fields): Form<MilestoneFields>,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    let mut errors = Errors::default();
    if let Some(valid) = validate(&fields, &mut errors) {
        let id: i64 = sqlx::query_scalar(
            "insert into milestones
                (product, title, epic_code, start_date, dev_end_date, qa_end_date, progress, description, approximate)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             returning id",
        )
        .bind(valid.product)
        .bind(valid.title)
        .bind(valid.epic_code)
        .bind(valid.start)
        .bind(valid.dev_end)
        .bind(valid.qa_end)
        .bind(valid.progress)
        .bind(valid.description)
        .bind(valid.approximate)
        .fetch_one(&state.pool)
        .await?;
        return Ok(ui::saved(htmx, "Hito creado", &format!("{DETAIL}/{id}")));
    }
    form_dialog(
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

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    let found = record(&state.pool, id).await?;
    form_dialog(
        &state,
        &user,
        htmx,
        StatusCode::OK,
        fields_of(&found),
        Some(id),
        Errors::default(),
    )
    .await
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(fields): Form<MilestoneFields>,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    record(&state.pool, id).await?;
    let mut errors = Errors::default();
    if let Some(valid) = validate(&fields, &mut errors) {
        sqlx::query(
            "update milestones set product = $2, title = $3, epic_code = $4, start_date = $5,
                previous_dev_end_date = case
                    when $6::date is distinct from dev_end_date and dev_end_date is not null
                    then dev_end_date else previous_dev_end_date end,
                dev_end_date = $6, qa_end_date = $7, progress = $8, description = $9,
                approximate = $10
             where id = $1",
        )
        .bind(id)
        .bind(valid.product)
        .bind(valid.title)
        .bind(valid.epic_code)
        .bind(valid.start)
        .bind(valid.dev_end)
        .bind(valid.qa_end)
        .bind(valid.progress)
        .bind(valid.description)
        .bind(valid.approximate)
        .execute(&state.pool)
        .await?;
        return Ok(ui::saved(
            htmx,
            "Hito actualizado",
            &format!("{DETAIL}/{id}"),
        ));
    }
    form_dialog(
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

async fn linked_count(pool: &PgPool, id: i64) -> Result<i64, AppError> {
    Ok(
        sqlx::query_scalar("select count(*) from deliverables where milestone_id = $1")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

pub async fn delete_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    let found = record(&state.pool, id).await?;
    let linked = linked_count(&state.pool, id).await?;
    let mut confirm = ui::confirm_for(
        format!("¿Eliminar {}?", found.title),
        "El hito se elimina por completo.".to_string(),
        format!("{DETAIL}/{id}/delete"),
        "Eliminar",
        LIST,
    );
    if linked > 0 {
        confirm.title = format!("{} no se puede eliminar", found.title);
        confirm.message = format!(
            "Tiene {linked} entregables enlazados. Cámbialos de hito o quítales el hito para poder eliminarlo."
        );
        confirm.notice_only = true;
    }
    ui::dialog(htmx, user.nav(), "Eliminar hito", StatusCode::OK, &confirm)
}

pub async fn delete(
    State(state): State<AppState>,
    Auth(user, _): Auth<AnyRole>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard(&user, true)?;
    record(&state.pool, id).await?;
    let linked = linked_count(&state.pool, id).await?;
    if linked > 0 {
        return Err(AppError::Conflict(format!(
            "El hito tiene {linked} entregables enlazados y no se puede eliminar"
        )));
    }
    sqlx::query("delete from milestones where id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(ui::saved(htmx, "Hito eliminado", LIST))
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn record(total: i64, delivered: i64) -> MilestoneRecord {
        MilestoneRecord {
            id: 1,
            product: "P".to_string(),
            title: "H".to_string(),
            epic_code: None,
            start_date: Some(date!(2026 - 10 - 14)),
            dev_end_date: Some(date!(2027 - 01 - 16)),
            previous_dev_end_date: None,
            qa_end_date: None,
            progress: "in_progress".to_string(),
            description: None,
            approximate: true,
            total,
            delivered,
            average_progress: if total == 0 {
                0.0
            } else {
                delivered as f64 / total as f64 * 100.0
            },
            earliest_open_internal: None,
            earliest_open_committed: None,
            latest_open_committed: None,
            latest_late_delivery: None,
            actual_dev_end: None,
        }
    }

    fn label(record: &MilestoneRecord) -> &'static str {
        let today = date!(2026 - 12 - 19);
        assess(record, Dates::new(today), today).label
    }

    #[test]
    fn external_and_done_milestones_keep_their_own_state() {
        let mut external = record(3, 0);
        external.progress = "external".to_string();
        assert_eq!(label(&external), "Externo");
        let mut done = record(3, 3);
        done.progress = "done".to_string();
        assert_eq!(label(&done), "Completado");
    }

    fn assessed(record: &MilestoneRecord) -> Assessment {
        let today = date!(2026 - 12 - 19);
        assess(record, Dates::new(today), today)
    }

    #[test]
    fn a_plan_that_ends_before_the_deadline_is_on_time() {
        let mut ahead = record(2, 1);
        ahead.start_date = Some(date!(2026 - 12 - 01));
        ahead.dev_end_date = Some(date!(2027 - 01 - 11));
        ahead.qa_end_date = Some(date!(2027 - 01 - 20));
        ahead.earliest_open_committed = Some(date!(2027 - 01 - 27));
        let status = assessed(&ahead);
        assert_eq!(status.label, "A tiempo");
        assert_eq!(
            status.note.as_deref(),
            Some("QA termina 20 ene 2027 · límite 27 ene 2027")
        );
    }

    #[test]
    fn a_plan_that_ends_after_the_deadline_overruns() {
        let mut overrun = record(4, 0);
        overrun.qa_end_date = Some(date!(2027 - 01 - 25));
        overrun.earliest_open_committed = Some(date!(2027 - 01 - 20));
        assert_eq!(label(&overrun), "Se pasa");
        let mut without_qa = record(4, 0);
        without_qa.earliest_open_committed = Some(date!(2027 - 01 - 10));
        assert_eq!(label(&without_qa), "Se pasa");
    }

    #[test]
    fn delivering_after_the_deadline_or_missing_it_overruns() {
        let mut late = record(2, 2);
        late.latest_late_delivery = Some(date!(2027 - 01 - 18));
        assert_eq!(label(&late), "Se pasa");
        let mut expired = record(2, 1);
        expired.dev_end_date = Some(date!(2026 - 12 - 10));
        expired.earliest_open_committed = Some(date!(2026 - 12 - 15));
        assert_eq!(label(&expired), "Se pasa");
    }

    #[test]
    fn progress_behind_the_elapsed_time_is_at_risk() {
        let behind = record(3, 2);
        let status = assessed(&behind);
        assert_eq!(status.label, "En riesgo");
        assert_eq!(
            status.note.as_deref(),
            Some("el avance (67 %) va por debajo del tiempo transcurrido (70 %)")
        );
        let mut steady = record(2, 1);
        steady.start_date = Some(date!(2026 - 12 - 01));
        assert_eq!(label(&steady), "A tiempo");
        assert_eq!(label(&record(0, 0)), "A tiempo");
    }

    #[test]
    fn average_progress_counts_instead_of_delivered_deliverables() {
        let mut partial = record(2, 0);
        partial.average_progress = 50.0;
        partial.start_date = Some(date!(2026 - 12 - 01));
        partial.dev_end_date = Some(date!(2027 - 01 - 06));
        assert_eq!(label(&partial), "A tiempo");
        partial.average_progress = 40.0;
        assert_eq!(label(&partial), "En riesgo");
    }

    #[test]
    fn progress_equal_to_the_elapsed_time_is_on_time() {
        let mut even = record(2, 0);
        even.start_date = Some(date!(2026 - 12 - 09));
        even.dev_end_date = Some(date!(2026 - 12 - 29));
        even.average_progress = 50.0;
        assert_eq!(label(&even), "A tiempo");
        even.average_progress = 70.0;
        assert_eq!(label(&even), "A tiempo");
    }

    #[test]
    fn an_open_deliverable_past_its_internal_date_is_at_risk() {
        let mut consumed = record(2, 0);
        consumed.start_date = Some(date!(2026 - 12 - 01));
        consumed.dev_end_date = Some(date!(2027 - 06 - 01));
        consumed.average_progress = 50.0;
        assert_eq!(label(&consumed), "A tiempo");
        consumed.earliest_open_internal = Some(date!(2026 - 12 - 18));
        let status = assessed(&consumed);
        assert_eq!(status.label, "En riesgo");
        assert_eq!(
            status.note.as_deref(),
            Some("la fecha interna de un entregable ya pasó")
        );
        consumed.earliest_open_internal = Some(date!(2026 - 12 - 19));
        assert_eq!(label(&consumed), "A tiempo");
    }

    #[test]
    fn overrunning_the_deadline_takes_precedence_over_risk() {
        let mut overrun = record(2, 0);
        overrun.earliest_open_internal = Some(date!(2026 - 12 - 01));
        overrun.earliest_open_committed = Some(date!(2027 - 01 - 10));
        assert_eq!(label(&overrun), "Se pasa");
    }
}
