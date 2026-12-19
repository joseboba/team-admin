use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub public_url: String,
    pub timezone: String,
    pub cookie_secure: bool,
    pub bootstrap_tl: Option<BootstrapTl>,
}

#[derive(Debug, Clone)]
pub struct BootstrapTl {
    pub email: String,
    pub name: String,
    pub password: String,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let port = match env::var("PORT") {
            Ok(value) => value
                .parse::<u16>()
                .map_err(|_| format!("PORT is not a valid port: {value}"))?,
            Err(_) => 8080,
        };
        let cookie_secure = match env::var("COOKIE_SECURE") {
            Ok(value) => match value.trim() {
                "true" => true,
                "false" => false,
                other => return Err(format!("COOKIE_SECURE must be true or false: {other}")),
            },
            Err(_) => true,
        };
        Ok(Self {
            database_url: required("DATABASE_URL")?,
            port,
            public_url: required("PUBLIC_URL")?.trim_end_matches('/').to_string(),
            timezone: required("APP_TIMEZONE")?,
            cookie_secure,
            bootstrap_tl: bootstrap_from_env()?,
        })
    }
}

fn required(name: &str) -> Result<String, String> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        _ => Err(format!("missing required environment variable {name}")),
    }
}

fn bootstrap_from_env() -> Result<Option<BootstrapTl>, String> {
    let email = optional("BOOTSTRAP_TL_EMAIL");
    let name = optional("BOOTSTRAP_TL_NAME");
    let password = optional("BOOTSTRAP_TL_PASSWORD");
    match (email, name, password) {
        (None, None, None) => Ok(None),
        (Some(email), Some(name), Some(password)) => {
            if password.chars().count() < 12 {
                return Err("BOOTSTRAP_TL_PASSWORD must have at least 12 characters".to_string());
            }
            Ok(Some(BootstrapTl {
                email: email.to_lowercase(),
                name,
                password,
            }))
        }
        _ => Err(
            "BOOTSTRAP_TL_EMAIL, BOOTSTRAP_TL_NAME and BOOTSTRAP_TL_PASSWORD must be set together"
                .to_string(),
        ),
    }
}

fn optional(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
