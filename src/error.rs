use askama::Template;
use askama_web::WebTemplate;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

#[derive(Debug)]
pub enum AppError {
    Unauthenticated,
    Forbidden,
    NotFound,
    Validation(String),
    Conflict(String),
    Internal(String),
}

#[derive(Template, WebTemplate)]
#[template(path = "error.html")]
struct ErrorPage {
    nav: Option<crate::auth::Nav>,
    status: u16,
    title: &'static str,
    message: String,
}

fn page(status: StatusCode, title: &'static str, message: String) -> Response {
    let body = ErrorPage {
        nav: None,
        status: status.as_u16(),
        title,
        message,
    };
    (status, body).into_response()
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            AppError::Unauthenticated => Redirect::to("/login").into_response(),
            AppError::Forbidden => page(
                StatusCode::FORBIDDEN,
                "Sin permiso",
                "No tienes permiso para ver esta página.".to_string(),
            ),
            AppError::NotFound => page(
                StatusCode::NOT_FOUND,
                "No encontrado",
                "La página o el registro que buscas no existe.".to_string(),
            ),
            AppError::Validation(message) => page(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Datos no válidos",
                message,
            ),
            AppError::Conflict(message) => page(StatusCode::CONFLICT, "Conflicto", message),
            AppError::Internal(message) => {
                tracing::error!(%message, "internal error");
                page(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Error interno",
                    "Ocurrió un error inesperado. Inténtalo de nuevo.".to_string(),
                )
            }
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        if let sqlx::Error::Database(database_error) = &error {
            match database_error.constraint() {
                Some("users_last_tl") => {
                    return AppError::Validation("Debe quedar al menos un tl activo".to_string());
                }
                Some("users_email_key") => {
                    return AppError::Validation("Ya existe un usuario con ese correo".to_string());
                }
                Some("users_country_code_fkey" | "holidays_country_code_fkey") => {
                    return AppError::Validation("El país no es válido".to_string());
                }
                Some("countries_pkey") => {
                    return AppError::Validation("Ya existe un país con ese código".to_string());
                }
                Some("holidays_pkey") => {
                    return AppError::Validation(
                        "Ya hay un festivo marcado ese día para ese país".to_string(),
                    );
                }
                Some("absences_no_overlap") => {
                    return AppError::Validation(
                        "Se cruza con otra ausencia pendiente o aprobada".to_string(),
                    );
                }
                Some("absences_one_early_per_month") => {
                    return AppError::Validation("Ya hay un early en ese mes".to_string());
                }
                Some("absence_types_code_key") => {
                    return AppError::Validation("Ya existe un tipo con ese nombre".to_string());
                }
                Some("absences_unit_matches_type") => {
                    return AppError::Validation(
                        "El tipo no admite esa medida: no se mide en días ni en horas".to_string(),
                    );
                }
                Some("absence_types_keep_measure") => {
                    return AppError::Validation(
                        "El tipo tiene ausencias que necesitan su medida actual".to_string(),
                    );
                }
                Some("date_change_requests_one_pending") => {
                    return AppError::Validation("Ya hay una propuesta pendiente".to_string());
                }
                Some("deliverables_jira_key_key") => {
                    return AppError::Validation("Esa historia ya está registrada".to_string());
                }
                Some("deliverables_owner_id_fkey") => {
                    return AppError::Validation("El responsable no es válido".to_string());
                }
                Some("deliverables_release_id_fkey") => {
                    return AppError::Validation("El release no es válido".to_string());
                }
                Some("absence_quotas_user_id_fkey") => {
                    return AppError::Validation("La persona no existe".to_string());
                }
                _ => {}
            }
        }
        AppError::Internal(error.to_string())
    }
}
