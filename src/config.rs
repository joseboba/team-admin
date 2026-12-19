use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub public_url: String,
    pub timezone: String,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let port = match env::var("PORT") {
            Ok(value) => value
                .parse::<u16>()
                .map_err(|_| format!("PORT is not a valid port: {value}"))?,
            Err(_) => 8080,
        };
        Ok(Self {
            database_url: required("DATABASE_URL")?,
            port,
            public_url: required("PUBLIC_URL")?.trim_end_matches('/').to_string(),
            timezone: required("APP_TIMEZONE")?,
        })
    }
}

fn required(name: &str) -> Result<String, String> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        _ => Err(format!("missing required environment variable {name}")),
    }
}
