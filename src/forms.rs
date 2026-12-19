use time::Date;
use time::macros::format_description;

use crate::error::AppError;

pub fn opt_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn required_text(value: &str, label: &str, max: usize) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max {
        return Err(AppError::Validation(format!(
            "{label} es obligatorio y admite hasta {max} caracteres"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn email(value: &str) -> Result<String, AppError> {
    let normalized = value.trim().to_lowercase();
    let valid = normalized
        .split_once('@')
        .is_some_and(|(local, domain)| !local.is_empty() && !domain.is_empty());
    if valid {
        Ok(normalized)
    } else {
        Err(AppError::Validation(
            "El correo no tiene un formato válido".to_string(),
        ))
    }
}

pub fn parse_date(value: &str) -> Result<Date, AppError> {
    Date::parse(value.trim(), format_description!("[year]-[month]-[day]"))
        .map_err(|_| AppError::Validation("La fecha no es válida, usa AAAA-MM-DD".to_string()))
}

pub fn opt_date(value: &str) -> Result<Option<Date>, AppError> {
    if value.trim().is_empty() {
        Ok(None)
    } else {
        parse_date(value).map(Some)
    }
}

pub fn opt_id(value: &str) -> Result<Option<i64>, AppError> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    value
        .trim()
        .parse::<i64>()
        .map(Some)
        .map_err(|_| AppError::Validation("El identificador no es válido".to_string()))
}

pub fn is_issue_key(value: &str) -> bool {
    let Some((project, number)) = value.split_once('-') else {
        return false;
    };
    project.len() >= 2
        && project.starts_with(|c: char| c.is_ascii_uppercase())
        && project
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

pub fn parse_amount(value: &str, label: &str, max: f64) -> Result<f64, AppError> {
    value
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|amount| amount.is_finite() && *amount >= 0.0 && *amount <= max)
        .ok_or_else(|| AppError::Validation(format!("{label} debe ser un número entre 0 y {max}")))
}

pub fn country_code(value: &str) -> Result<String, AppError> {
    let code = value.trim().to_uppercase();
    if code.chars().count() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) {
        Ok(code)
    } else {
        Err(AppError::Validation("El país no es válido".to_string()))
    }
}
