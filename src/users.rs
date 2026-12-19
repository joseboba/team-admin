use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::PgPool;

use crate::auth::{self, Auth, Nav, Role, TlOnly};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;

pub struct UserRow {
    id: i64,
    name: String,
    email: String,
    role_label: &'static str,
    specialty: String,
    country_code: String,
    active: bool,
}

pub struct RoleOption {
    value: &'static str,
    label: &'static str,
    selected: bool,
}

pub struct CountryOption {
    code: String,
    name: String,
    selected: bool,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/users.html")]
pub struct UsersPage {
    nav: Option<Nav>,
    rows: Vec<UserRow>,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/user_form.html")]
pub struct UserFormPage {
    nav: Option<Nav>,
    editing: bool,
    id: i64,
    name: String,
    email: String,
    specialty: String,
    jira_account_id: String,
    active: bool,
    roles: Vec<RoleOption>,
    countries: Vec<CountryOption>,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/temp_password.html")]
pub struct TempPasswordPage {
    nav: Option<Nav>,
    name: String,
    email: String,
    password: String,
}

#[derive(Deserialize)]
pub struct CreateForm {
    name: String,
    email: String,
    role: String,
    specialty: String,
    country_code: String,
    #[serde(default)]
    jira_account_id: String,
}

#[derive(Deserialize)]
pub struct UpdateForm {
    name: String,
    email: String,
    specialty: String,
    country_code: String,
    #[serde(default)]
    jira_account_id: String,
}

#[derive(Deserialize)]
pub struct RoleForm {
    role: String,
}

#[derive(Deserialize)]
pub struct ActiveForm {
    active: bool,
}

fn role_options(selected: Role) -> Vec<RoleOption> {
    Role::ALL
        .into_iter()
        .map(|role| RoleOption {
            value: role.as_str(),
            label: role.label(),
            selected: role == selected,
        })
        .collect()
}

async fn country_options(pool: &PgPool, selected: &str) -> Result<Vec<CountryOption>, AppError> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("select code, name from countries order by name")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(code, name)| CountryOption {
            selected: code == selected,
            code,
            name,
        })
        .collect())
}

fn parse_role(value: &str) -> Result<Role, AppError> {
    Role::parse(value).ok_or_else(|| AppError::Validation("El perfil no es válido".to_string()))
}

fn jira_account_id(value: &str) -> Result<Option<String>, AppError> {
    match forms::opt_text(value) {
        Some(text) if text.chars().count() > 128 => Err(AppError::Validation(
            "La cuenta de Jira admite hasta 128 caracteres".to_string(),
        )),
        other => Ok(other),
    }
}

fn specialty(value: &str) -> Result<Option<String>, AppError> {
    match forms::opt_text(value) {
        Some(text) if text.chars().count() > 40 => Err(AppError::Validation(
            "La especialidad admite hasta 40 caracteres".to_string(),
        )),
        other => Ok(other),
    }
}

pub async fn list(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<UsersPage, AppError> {
    let rows: Vec<(i64, String, String, String, String, String, bool)> = sqlx::query_as(
        "select id, name, email, role, coalesce(specialty, ''), country_code, active
         from users order by active desc, name",
    )
    .fetch_all(&state.pool)
    .await?;
    let rows = rows
        .into_iter()
        .map(
            |(id, name, email, role, specialty, country_code, active)| UserRow {
                id,
                name,
                email,
                role_label: Role::parse(&role).map_or("", Role::label),
                specialty,
                country_code,
                active,
            },
        )
        .collect();
    Ok(UsersPage {
        nav: user.nav(),
        rows,
    })
}

pub async fn new_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
) -> Result<UserFormPage, AppError> {
    Ok(UserFormPage {
        nav: user.nav(),
        editing: false,
        id: 0,
        name: String::new(),
        email: String::new(),
        specialty: String::new(),
        jira_account_id: String::new(),
        active: true,
        roles: role_options(Role::Dev),
        countries: country_options(&state.pool, "GT").await?,
    })
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Form(form): Form<CreateForm>,
) -> Result<TempPasswordPage, AppError> {
    let name = forms::required_text(&form.name, "El nombre", 120)?;
    let email = forms::email(&form.email)?;
    let role = parse_role(&form.role)?;
    let specialty = specialty(&form.specialty)?;
    let country_code = forms::country_code(&form.country_code)?;
    let jira_account_id = jira_account_id(&form.jira_account_id)?;
    let password = auth::temp_password();
    let password_hash = auth::hash_password(password.clone()).await?;
    sqlx::query(
        "insert into users (name, email, password_hash, role, specialty, country_code, jira_account_id)
         values ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&name)
    .bind(&email)
    .bind(password_hash)
    .bind(role.as_str())
    .bind(specialty)
    .bind(country_code)
    .bind(jira_account_id)
    .execute(&state.pool)
    .await?;
    Ok(TempPasswordPage {
        nav: user.nav(),
        name,
        email,
        password,
    })
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<UserFormPage, AppError> {
    let row: Option<(String, String, String, String, String, String, bool)> = sqlx::query_as(
        "select name, email, role, coalesce(specialty, ''), country_code,
            coalesce(jira_account_id, ''), active
         from users where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let (name, email, role, specialty, country_code, jira_account_id, active) =
        row.ok_or(AppError::NotFound)?;
    let role = parse_role(&role)?;
    Ok(UserFormPage {
        nav: user.nav(),
        editing: true,
        id,
        name,
        email,
        specialty,
        jira_account_id,
        active,
        roles: role_options(role),
        countries: country_options(&state.pool, &country_code).await?,
    })
}

pub async fn update(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<UpdateForm>,
) -> Result<Redirect, AppError> {
    let name = forms::required_text(&form.name, "El nombre", 120)?;
    let email = forms::email(&form.email)?;
    let specialty = specialty(&form.specialty)?;
    let country_code = forms::country_code(&form.country_code)?;
    let jira_account_id = jira_account_id(&form.jira_account_id)?;
    let result = sqlx::query(
        "update users
         set name = $2, email = $3, specialty = $4, country_code = $5, jira_account_id = $6
         where id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(email)
    .bind(specialty)
    .bind(country_code)
    .bind(jira_account_id)
    .execute(&state.pool)
    .await?;
    expect_updated(result.rows_affected())?;
    Ok(Redirect::to("/admin/users"))
}

pub async fn change_role(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<RoleForm>,
) -> Result<Redirect, AppError> {
    let role = parse_role(&form.role)?;
    let result = sqlx::query("update users set role = $2 where id = $1")
        .bind(id)
        .bind(role.as_str())
        .execute(&state.pool)
        .await?;
    expect_updated(result.rows_affected())?;
    Ok(Redirect::to("/admin/users"))
}

pub async fn set_active(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Path(id): Path<i64>,
    Form(form): Form<ActiveForm>,
) -> Result<Redirect, AppError> {
    let result = sqlx::query("update users set active = $2 where id = $1")
        .bind(id)
        .bind(form.active)
        .execute(&state.pool)
        .await?;
    expect_updated(result.rows_affected())?;
    Ok(Redirect::to("/admin/users"))
}

pub async fn reset_password(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let password = auth::temp_password();
    let password_hash = auth::hash_password(password.clone()).await?;
    let row: Option<(String, String)> = sqlx::query_as(
        "update users set password_hash = $2, must_change_password = true
         where id = $1 returning name, email",
    )
    .bind(id)
    .bind(password_hash)
    .fetch_optional(&state.pool)
    .await?;
    let (name, email) = row.ok_or(AppError::NotFound)?;
    Ok(TempPasswordPage {
        nav: user.nav(),
        name,
        email,
        password,
    }
    .into_response())
}

fn expect_updated(rows: u64) -> Result<(), AppError> {
    if rows == 0 {
        Err(AppError::NotFound)
    } else {
        Ok(())
    }
}
