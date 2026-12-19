use std::marker::PhantomData;
use std::sync::OnceLock;

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use askama::Template;
use askama_web::WebTemplate;
use axum::Form;
use axum::extract::{FromRef, FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use rand::RngExt;
use serde::Deserialize;
use sqlx::PgPool;
use tower_sessions::Session;

use crate::config::Config;
use crate::error::AppError;
use crate::state::AppState;

const MIN_PASSWORD_CHARS: usize = 10;
const MAX_FAILED_LOGINS: i32 = 5;
const GENERIC_LOGIN_ERROR: &str = "Correo o contraseña incorrectos";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Tl,
    Manager,
    Dev,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Tl, Role::Manager, Role::Dev];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Tl => "tl",
            Role::Manager => "manager",
            Role::Dev => "dev",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Tl => "Líder técnico",
            Role::Manager => "Jefatura",
            Role::Dev => "Desarrollo",
        }
    }

    pub fn parse(value: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.as_str() == value)
    }
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub path: String,
    pub pending_absences: i64,
    pub pending_dates: i64,
}

#[derive(Debug, Clone)]
pub struct Nav {
    pub path: String,
    pub name: String,
    pub label: &'static str,
    pub is_tl: bool,
    pub is_manager: bool,
    pub can_request: bool,
    pub initials: String,
    pub pending_absences: i64,
    pub pending_dates: i64,
}

impl CurrentUser {
    pub fn nav(&self) -> Option<Nav> {
        Some(Nav {
            path: self.path.clone(),
            name: self.name.clone(),
            label: self.role.label(),
            is_tl: self.role == Role::Tl,
            is_manager: self.role == Role::Manager,
            can_request: self.role != Role::Manager,
            initials: initials(&self.name),
            pending_absences: self.pending_absences,
            pending_dates: self.pending_dates,
        })
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

impl Nav {
    pub fn pending_total(&self) -> i64 {
        self.pending_absences + self.pending_dates
    }

    pub fn at(&self, href: &str) -> bool {
        let exact_only = matches!(href, "/" | "/absences");
        self.path == href || (!exact_only && self.path.starts_with(&format!("{href}/")))
    }
}

pub trait Allowed {
    const ROLES: &'static [Role];
    const ALLOW_PENDING_PASSWORD: bool = false;
}

pub struct AnyRole;
pub struct PasswordChange;
pub struct TlOnly;
pub struct TlOrManager;
pub struct TlOrDev;
pub struct DevOnly;

impl Allowed for AnyRole {
    const ROLES: &'static [Role] = &Role::ALL;
}

impl Allowed for PasswordChange {
    const ROLES: &'static [Role] = &Role::ALL;
    const ALLOW_PENDING_PASSWORD: bool = true;
}

impl Allowed for TlOnly {
    const ROLES: &'static [Role] = &[Role::Tl];
}

impl Allowed for TlOrManager {
    const ROLES: &'static [Role] = &[Role::Tl, Role::Manager];
}

impl Allowed for TlOrDev {
    const ROLES: &'static [Role] = &[Role::Tl, Role::Dev];
}

impl Allowed for DevOnly {
    const ROLES: &'static [Role] = &[Role::Dev];
}

pub struct Auth<A: Allowed>(pub CurrentUser, pub PhantomData<A>);

fn unauthenticated(htmx: bool) -> Response {
    if htmx {
        (StatusCode::OK, [("HX-Redirect", "/login")]).into_response()
    } else {
        AppError::Unauthenticated.into_response()
    }
}

impl<A, S> FromRequestParts<S> for Auth<A>
where
    A: Allowed + Send + Sync,
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Response> {
        let app_state = AppState::from_ref(state);
        let htmx = parts.headers.contains_key("hx-request");
        let session = Session::from_request_parts(parts, state)
            .await
            .map_err(|(status, _)| status.into_response())?;
        let internal = |error: String| AppError::Internal(error).into_response();

        let uid = session
            .get::<i64>("uid")
            .await
            .map_err(|error| internal(error.to_string()))?;
        let av = session
            .get::<i32>("av")
            .await
            .map_err(|error| internal(error.to_string()))?;
        let (Some(uid), Some(av)) = (uid, av) else {
            return Err(unauthenticated(htmx));
        };

        let row: Option<(i64, String, String, bool, bool, i32)> = sqlx::query_as(
            "select id, name, role, active, must_change_password, auth_version from users where id = $1",
        )
        .bind(uid)
        .fetch_optional(&app_state.pool)
        .await
        .map_err(|error| internal(error.to_string()))?;

        let Some((id, name, role, active, must_change_password, auth_version)) = row else {
            let _ = session.flush().await;
            return Err(unauthenticated(htmx));
        };
        if !active || auth_version != av {
            let _ = session.flush().await;
            return Err(unauthenticated(htmx));
        }
        if must_change_password && !A::ALLOW_PENDING_PASSWORD {
            return Err(Redirect::to("/account/password").into_response());
        }
        let role = Role::parse(&role).ok_or_else(|| internal(format!("unknown role {role}")))?;
        if !A::ROLES.contains(&role) {
            return Err(AppError::Forbidden.into_response());
        }
        let path = parts.uri.path().to_string();
        let (pending_absences, pending_dates) = if role == Role::Tl {
            sqlx::query_as(
                "select (select count(*) from absences where status = 'pending'),
                        (select count(*) from date_change_requests where status = 'pending')",
            )
            .fetch_one(&app_state.pool)
            .await
            .map_err(|error| internal(error.to_string()))?
        } else {
            (0, 0)
        };
        Ok(Auth(
            CurrentUser {
                id,
                name,
                role,
                path,
                pending_absences,
                pending_dates,
            },
            PhantomData,
        ))
    }
}

fn hash_blocking(password: &str) -> Result<String, AppError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| AppError::Internal(error.to_string()))
}

fn verify_blocking(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

pub fn decoy_hash() -> &'static str {
    static DECOY: OnceLock<String> = OnceLock::new();
    DECOY.get_or_init(|| hash_blocking(&temp_password()).unwrap_or_default())
}

pub async fn hash_password(password: String) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || hash_blocking(&password))
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?
}

pub async fn verify_password(password: String, stored: String) -> Result<bool, AppError> {
    tokio::task::spawn_blocking(move || verify_blocking(&password, &stored))
        .await
        .map_err(|error| AppError::Internal(error.to_string()))
}

pub fn temp_password() -> String {
    let mut rng = rand::rng();
    (0..14)
        .map(|_| rng.sample(rand::distr::Alphanumeric) as char)
        .collect()
}

pub async fn bootstrap_tl(pool: &PgPool, config: &Config) -> Result<(), AppError> {
    let Some(bootstrap) = &config.bootstrap_tl else {
        return Ok(());
    };
    let exists: bool =
        sqlx::query_scalar("select exists (select 1 from users where role = 'tl' and active)")
            .fetch_one(pool)
            .await?;
    if exists {
        return Ok(());
    }
    let password_hash = hash_password(bootstrap.password.clone()).await?;
    sqlx::query(
        "insert into users (name, email, password_hash, role, must_change_password)
         values ($1, $2, $3, 'tl', true)
         on conflict (email) do update set role = 'tl', active = true,
             password_hash = excluded.password_hash, must_change_password = true",
    )
    .bind(&bootstrap.name)
    .bind(&bootstrap.email)
    .bind(password_hash)
    .execute(pool)
    .await?;
    tracing::info!("bootstrap tl ensured");
    Ok(())
}

#[derive(Template, WebTemplate)]
#[template(path = "login.html")]
struct LoginPage {
    nav: Option<Nav>,
    error: Option<String>,
    email: String,
}

#[derive(Deserialize)]
pub struct LoginForm {
    email: String,
    password: String,
}

pub async fn login_form(session: Session) -> Result<Response, AppError> {
    let uid = session
        .get::<i64>("uid")
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;
    if uid.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    Ok(LoginPage {
        nav: None,
        error: None,
        email: String::new(),
    }
    .into_response())
}

type LoginRow = (i64, String, bool, bool, i32, bool);

pub async fn login_submit(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<LoginForm>,
) -> Result<Response, AppError> {
    let email = form.email.trim().to_lowercase();
    let row: Option<LoginRow> = sqlx::query_as(
        "select id, password_hash, active, must_change_password, auth_version,
                coalesce(locked_until > now(), false)
         from users where email = $1",
    )
    .bind(&email)
    .fetch_optional(&state.pool)
    .await?;

    let Some((id, stored, active, must_change_password, auth_version, locked)) = row else {
        verify_password(form.password, decoy_hash().to_string()).await?;
        return Ok(login_failure(email));
    };
    if locked || !active {
        verify_password(form.password, stored).await?;
        return Ok(login_failure(email));
    }
    if !verify_password(form.password, stored).await? {
        sqlx::query(
            "update users set
                failed_logins = case when failed_logins + 1 >= $2 then 0 else failed_logins + 1 end,
                locked_until = case when failed_logins + 1 >= $2 then now() + interval '15 minutes' else locked_until end
             where id = $1",
        )
        .bind(id)
        .bind(MAX_FAILED_LOGINS)
        .execute(&state.pool)
        .await?;
        return Ok(login_failure(email));
    }

    sqlx::query("update users set failed_logins = 0, locked_until = null where id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    let internal = |error: tower_sessions::session::Error| AppError::Internal(error.to_string());
    session.cycle_id().await.map_err(internal)?;
    session.insert("uid", id).await.map_err(internal)?;
    session.insert("av", auth_version).await.map_err(internal)?;
    let target = if must_change_password {
        "/account/password"
    } else {
        "/"
    };
    Ok(Redirect::to(target).into_response())
}

fn login_failure(email: String) -> Response {
    let page = LoginPage {
        nav: None,
        error: Some(GENERIC_LOGIN_ERROR.to_string()),
        email,
    };
    (StatusCode::UNAUTHORIZED, page).into_response()
}

pub async fn logout(session: Session) -> Result<Redirect, AppError> {
    session
        .flush()
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(Redirect::to("/login"))
}

#[derive(Template, WebTemplate)]
#[template(path = "account_password.html")]
struct PasswordPage {
    nav: Option<Nav>,
    error: Option<String>,
    forced: bool,
}

#[derive(Deserialize)]
pub struct PasswordForm {
    current: String,
    new: String,
    confirm: String,
}

pub async fn password_form(
    State(state): State<AppState>,
    Auth(user, _): Auth<PasswordChange>,
) -> Result<Response, AppError> {
    let forced = must_change_password(&state.pool, user.id).await?;
    Ok(PasswordPage {
        nav: user.nav(),
        error: None,
        forced,
    }
    .into_response())
}

async fn must_change_password(pool: &PgPool, id: i64) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar("select must_change_password from users where id = $1")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

pub async fn password_submit(
    State(state): State<AppState>,
    session: Session,
    Auth(user, _): Auth<PasswordChange>,
    Form(form): Form<PasswordForm>,
) -> Result<Response, AppError> {
    let forced = must_change_password(&state.pool, user.id).await?;
    let rejection = |message: &str| {
        let page = PasswordPage {
            nav: user.nav(),
            error: Some(message.to_string()),
            forced,
        };
        (StatusCode::UNPROCESSABLE_ENTITY, page).into_response()
    };
    if form.new.chars().count() < MIN_PASSWORD_CHARS {
        return Ok(rejection(
            "La contraseña nueva debe tener al menos 10 caracteres",
        ));
    }
    if form.new != form.confirm {
        return Ok(rejection(
            "La confirmación no coincide con la contraseña nueva",
        ));
    }
    let stored: String = sqlx::query_scalar("select password_hash from users where id = $1")
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    if !verify_password(form.current, stored).await? {
        return Ok(rejection("La contraseña actual no es correcta"));
    }
    let password_hash = hash_password(form.new).await?;
    let auth_version: i32 = sqlx::query_scalar(
        "update users set password_hash = $2, must_change_password = false
         where id = $1 returning auth_version",
    )
    .bind(user.id)
    .bind(password_hash)
    .fetch_one(&state.pool)
    .await?;
    session
        .insert("av", auth_version)
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(Redirect::to("/").into_response())
}
