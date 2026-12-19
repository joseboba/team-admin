use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use sqlx::PgPool;

use crate::auth::{self, Auth, Nav, Role, TlOnly};
use crate::error::AppError;
use crate::forms;
use crate::state::AppState;
use crate::ui::{self, Choice, Confirm, Errors, Htmx, Secret, choice};

const LIST: &str = "/admin/users";

pub struct UserRow {
    id: i64,
    name: String,
    email: String,
    role_label: &'static str,
    specialty: String,
    country_code: String,
    active: bool,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin/users.html")]
pub struct UsersPage {
    nav: Option<Nav>,
    rows: Vec<UserRow>,
}

#[derive(Template)]
#[template(path = "admin/user_form.html")]
pub struct UserForm {
    editing: bool,
    id: i64,
    name: String,
    email: String,
    specialty: String,
    jira_account_id: String,
    roles: Vec<Choice>,
    countries: Vec<Choice>,
    errors: Errors,
}

#[derive(Deserialize)]
pub struct CreateForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    specialty: String,
    #[serde(default)]
    country_code: String,
    #[serde(default)]
    jira_account_id: String,
}

#[derive(Deserialize)]
pub struct UpdateForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    specialty: String,
    #[serde(default)]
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

struct Profile {
    name: String,
    email: String,
    specialty: Option<String>,
    country_code: String,
    jira_account_id: Option<String>,
}

fn role_choices(selected: &str) -> Vec<Choice> {
    Role::ALL
        .into_iter()
        .map(|role| choice(role.as_str(), role.label(), role.as_str() == selected))
        .collect()
}

async fn country_choices(pool: &PgPool, selected: &str) -> Result<Vec<Choice>, AppError> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("select code, name from countries order by name")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(code, name)| {
            let is_selected = code == selected;
            choice(code, name, is_selected)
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

fn profile(
    name: &str,
    email: &str,
    specialty_text: &str,
    country: &str,
    jira: &str,
    errors: &mut Errors,
) -> Option<Profile> {
    let name = errors.check("name", forms::required_text(name, "El nombre", 120));
    let email = errors.check("email", forms::email(email));
    let specialty = errors.check("specialty", specialty(specialty_text));
    let country_code = errors.check("country_code", forms::country_code(country));
    let jira_account_id = errors.check("jira_account_id", jira_account_id(jira));
    Some(Profile {
        name: name?,
        email: email?,
        specialty: specialty?,
        country_code: country_code?,
        jira_account_id: jira_account_id?,
    })
}

async fn render_form(
    state: &AppState,
    htmx: bool,
    nav: Option<Nav>,
    status: StatusCode,
    mut form: UserForm,
    country: &str,
    role: &str,
) -> Result<Response, AppError> {
    form.countries = country_choices(&state.pool, country).await?;
    form.roles = role_choices(role);
    let title = if form.editing {
        "Editar usuario"
    } else {
        "Nuevo usuario"
    };
    ui::dialog(htmx, nav, title, status, &form)
}

fn blank_form(editing: bool, id: i64) -> UserForm {
    UserForm {
        editing,
        id,
        name: String::new(),
        email: String::new(),
        specialty: String::new(),
        jira_account_id: String::new(),
        roles: Vec::new(),
        countries: Vec::new(),
        errors: Errors::default(),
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
    Htmx(htmx): Htmx,
) -> Result<Response, AppError> {
    render_form(
        &state,
        htmx,
        user.nav(),
        StatusCode::OK,
        blank_form(false, 0),
        "GT",
        "dev",
    )
    .await
}

pub async fn create(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Form(form): Form<CreateForm>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let role = errors.check("role", parse_role(&form.role));
    let parsed = profile(
        &form.name,
        &form.email,
        &form.specialty,
        &form.country_code,
        &form.jira_account_id,
        &mut errors,
    );
    if let (Some(profile), Some(role)) = (parsed, role) {
        let password = auth::temp_password();
        let password_hash = auth::hash_password(password.clone()).await?;
        let inserted = sqlx::query(
            "insert into users (name, email, password_hash, role, specialty, country_code, jira_account_id)
             values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(&profile.name)
        .bind(&profile.email)
        .bind(password_hash)
        .bind(role.as_str())
        .bind(&profile.specialty)
        .bind(&profile.country_code)
        .bind(&profile.jira_account_id)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match inserted {
            Ok(_) => {
                let secret = Secret {
                    title: "Contraseña temporal".to_string(),
                    lead: format!(
                        "Comparte esta contraseña con {} ({}). Solo se muestra ahora; deberá cambiarla al ingresar.",
                        profile.name, profile.email
                    ),
                    password,
                    back_href: LIST.to_string(),
                };
                return ui::saved_then(
                    htmx,
                    user.nav(),
                    "Contraseña temporal",
                    "Usuario creado",
                    &secret,
                );
            }
            Err(AppError::Validation(message)) => errors.set_general(message),
            Err(error) => return Err(error),
        }
    }
    let view = UserForm {
        name: form.name,
        email: form.email,
        specialty: form.specialty,
        jira_account_id: form.jira_account_id,
        errors,
        ..blank_form(false, 0)
    };
    render_form(
        &state,
        htmx,
        user.nav(),
        StatusCode::UNPROCESSABLE_ENTITY,
        view,
        &form.country_code,
        &form.role,
    )
    .await
}

pub async fn edit_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let row: Option<(String, String, String, String, String, String)> = sqlx::query_as(
        "select name, email, role, coalesce(specialty, ''), country_code,
            coalesce(jira_account_id, '')
         from users where id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let (name, email, role, specialty, country_code, jira_account_id) =
        row.ok_or(AppError::NotFound)?;
    let view = UserForm {
        name,
        email,
        specialty,
        jira_account_id,
        ..blank_form(true, id)
    };
    render_form(
        &state,
        htmx,
        user.nav(),
        StatusCode::OK,
        view,
        &country_code,
        &role,
    )
    .await
}

pub async fn update(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<UpdateForm>,
) -> Result<Response, AppError> {
    let mut errors = Errors::default();
    let role = if form.role.trim().is_empty() {
        Some(None)
    } else {
        errors
            .check("role", parse_role(&form.role))
            .map(|role| Some(role.as_str()))
    };
    let parsed = profile(
        &form.name,
        &form.email,
        &form.specialty,
        &form.country_code,
        &form.jira_account_id,
        &mut errors,
    );
    if let (Some(profile), Some(role)) = (parsed, role) {
        let updated = sqlx::query(
            "update users
             set name = $2, email = $3, specialty = $4, country_code = $5, jira_account_id = $6,
                 role = coalesce($7, role)
             where id = $1",
        )
        .bind(id)
        .bind(&profile.name)
        .bind(&profile.email)
        .bind(&profile.specialty)
        .bind(&profile.country_code)
        .bind(&profile.jira_account_id)
        .bind(role)
        .execute(&state.pool)
        .await
        .map_err(AppError::from);
        match updated {
            Ok(result) => {
                expect_updated(result.rows_affected())?;
                return Ok(ui::saved(htmx, "Usuario actualizado", LIST));
            }
            Err(AppError::Validation(message)) => errors.set_general(message),
            Err(error) => return Err(error),
        }
    }
    let view = UserForm {
        name: form.name,
        email: form.email,
        specialty: form.specialty,
        jira_account_id: form.jira_account_id,
        errors,
        ..blank_form(true, id)
    };
    render_form(
        &state,
        htmx,
        user.nav(),
        StatusCode::UNPROCESSABLE_ENTITY,
        view,
        &form.country_code,
        &form.role,
    )
    .await
}

pub async fn change_role(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<RoleForm>,
) -> Result<Response, AppError> {
    let role = parse_role(&form.role)?;
    let result = sqlx::query("update users set role = $2 where id = $1")
        .bind(id)
        .bind(role.as_str())
        .execute(&state.pool)
        .await?;
    expect_updated(result.rows_affected())?;
    Ok(ui::saved(htmx, "Perfil actualizado", LIST))
}

async fn name_of(pool: &PgPool, id: i64) -> Result<String, AppError> {
    sqlx::query_scalar("select name from users where id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn disable_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let name = name_of(&state.pool, id).await?;
    let mut confirm = ui::confirm_for(
        format!("¿Deshabilitar a {name}?"),
        "No podrá ingresar y se cerrarán sus sesiones abiertas. Su historial se conserva y puedes habilitarla de nuevo.".to_string(),
        format!("/admin/users/{id}/active"),
        "Deshabilitar",
        LIST,
    );
    confirm.fields = vec![("active".to_string(), "false".to_string())];
    ui::dialog(
        htmx,
        user.nav(),
        "Deshabilitar usuario",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn reset_confirm(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let name = name_of(&state.pool, id).await?;
    let confirm: Confirm = ui::confirm_for(
        format!("¿Restablecer la contraseña de {name}?"),
        "Se genera una contraseña temporal nueva y se cierran sus sesiones abiertas.".to_string(),
        format!("/admin/users/{id}/reset-password"),
        "Restablecer",
        LIST,
    );
    ui::dialog(
        htmx,
        user.nav(),
        "Restablecer contraseña",
        StatusCode::OK,
        &confirm,
    )
}

pub async fn set_active(
    State(state): State<AppState>,
    Auth(_, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
    Path(id): Path<i64>,
    Form(form): Form<ActiveForm>,
) -> Result<Response, AppError> {
    let result = sqlx::query("update users set active = $2 where id = $1")
        .bind(id)
        .bind(form.active)
        .execute(&state.pool)
        .await;
    match result.map_err(AppError::from) {
        Ok(result) => expect_updated(result.rows_affected())?,
        Err(AppError::Validation(message)) if htmx => {
            let mut confirm = ui::confirm_for(
                "No se puede deshabilitar".to_string(),
                message,
                String::new(),
                "",
                LIST,
            );
            confirm.notice_only = true;
            return ui::dialog(
                htmx,
                None,
                "No se puede deshabilitar",
                StatusCode::UNPROCESSABLE_ENTITY,
                &confirm,
            );
        }
        Err(error) => return Err(error),
    }
    let message = if form.active {
        "Usuario habilitado"
    } else {
        "Usuario deshabilitado"
    };
    Ok(ui::saved(htmx, message, LIST))
}

pub async fn reset_password(
    State(state): State<AppState>,
    Auth(user, _): Auth<TlOnly>,
    Htmx(htmx): Htmx,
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
    let secret = Secret {
        title: "Contraseña temporal".to_string(),
        lead: format!(
            "Comparte esta contraseña con {name} ({email}). Solo se muestra ahora; deberá cambiarla al ingresar."
        ),
        password,
        back_href: LIST.to_string(),
    };
    ui::saved_then(
        htmx,
        user.nav(),
        "Contraseña temporal",
        "Contraseña restablecida",
        &secret,
    )
}

fn expect_updated(rows: u64) -> Result<(), AppError> {
    if rows == 0 {
        Err(AppError::NotFound)
    } else {
        Ok(())
    }
}
