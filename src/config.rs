use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub public_url: String,
    pub timezone: String,
    pub cookie_secure: bool,
    pub bootstrap_tl: Option<BootstrapTl>,
    pub jira: Option<JiraSettings>,
    pub jira_sync_interval_minutes: u64,
}

#[derive(Debug, Clone)]
pub struct JiraSettings {
    pub base_url: String,
    pub email: String,
    pub api_token: String,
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
            jira: jira_from_env()?,
            jira_sync_interval_minutes: sync_interval_from_env()?,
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

fn jira_from_env() -> Result<Option<JiraSettings>, String> {
    match (
        optional("JIRA_BASE_URL"),
        optional("JIRA_EMAIL"),
        optional("JIRA_API_TOKEN"),
    ) {
        (None, None, None) => Ok(None),
        (Some(base_url), Some(email), Some(api_token)) => Ok(Some(JiraSettings {
            base_url: base_url.trim_end_matches('/').to_string(),
            email,
            api_token,
        })),
        _ => Err("JIRA_BASE_URL, JIRA_EMAIL and JIRA_API_TOKEN must be set together".to_string()),
    }
}

fn sync_interval_from_env() -> Result<u64, String> {
    match optional("JIRA_SYNC_INTERVAL_MINUTES") {
        None => Ok(30),
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|minutes| *minutes > 0)
            .ok_or_else(|| {
                format!("JIRA_SYNC_INTERVAL_MINUTES must be a positive number: {value}")
            }),
    }
}
