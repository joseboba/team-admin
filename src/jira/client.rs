use std::fmt;
use std::time::Duration;

use reqwest::header::RETRY_AFTER;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::mapping::{ChangelogPage, SearchPage};

const TIMEOUT: Duration = Duration::from_secs(20);
const SERVER_RETRY_WAIT: Duration = Duration::from_secs(5);
const MAX_RETRY_AFTER: u64 = 60;
const MAX_BODY: usize = 500;

#[derive(Debug)]
pub enum JiraError {
    Auth,
    Http(u16, String),
    Network(String),
    Decode(String),
    TooManyIssues,
}

impl fmt::Display for JiraError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JiraError::Auth => write!(formatter, "credencial inválida o sin permisos"),
            JiraError::Http(status, body) => write!(formatter, "Jira respondió {status}: {body}"),
            JiraError::Network(message) => {
                write!(formatter, "no se pudo contactar a Jira: {message}")
            }
            JiraError::Decode(message) => {
                write!(formatter, "respuesta de Jira no válida: {message}")
            }
            JiraError::TooManyIssues => write!(formatter, "la consulta JQL trae demasiadas tareas"),
        }
    }
}

#[derive(Clone)]
pub struct JiraClient {
    http: Client,
    base_url: String,
    email: String,
    token: String,
}

#[derive(Serialize)]
struct SearchBody<'a> {
    jql: &'a str,
    fields: [&'static str; 7],
    #[serde(rename = "maxResults")]
    max_results: u32,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<&'a str>,
}

#[derive(Deserialize)]
struct Myself {
    #[serde(rename = "displayName")]
    display_name: String,
}

impl JiraClient {
    pub fn new(base_url: &str, email: &str, token: &str) -> Result<JiraClient, JiraError> {
        let http = Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| JiraError::Network(error.to_string()))?;
        Ok(JiraClient {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            email: email.to_string(),
            token: token.to_string(),
        })
    }

    fn authorized(&self, request: RequestBuilder) -> RequestBuilder {
        request.basic_auth(&self.email, Some(&self.token))
    }

    async fn call<T: DeserializeOwned>(
        &self,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<T, JiraError> {
        let mut retried = false;
        loop {
            let response = match self.authorized(build()).send().await {
                Ok(response) => response,
                Err(error) if !retried => {
                    tracing::warn!(%error, "jira request failed, retrying");
                    retried = true;
                    tokio::time::sleep(SERVER_RETRY_WAIT).await;
                    continue;
                }
                Err(error) => return Err(JiraError::Network(error.to_string())),
            };
            let status = response.status();
            if status.is_success() {
                return response
                    .json::<T>()
                    .await
                    .map_err(|error| JiraError::Decode(error.to_string()));
            }
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                return Err(JiraError::Auth);
            }
            if !retried && status == StatusCode::TOO_MANY_REQUESTS {
                retried = true;
                let wait = response
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .unwrap_or(1)
                    .min(MAX_RETRY_AFTER);
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            if !retried && status.is_server_error() {
                retried = true;
                tokio::time::sleep(SERVER_RETRY_WAIT).await;
                continue;
            }
            let body = response.text().await.unwrap_or_default();
            return Err(JiraError::Http(
                status.as_u16(),
                body.chars().take(MAX_BODY).collect(),
            ));
        }
    }

    pub async fn search_page(
        &self,
        jql: &str,
        next_page_token: Option<&str>,
    ) -> Result<SearchPage, JiraError> {
        let url = format!("{}/rest/api/3/search/jql", self.base_url);
        let body = SearchBody {
            jql,
            fields: [
                "summary",
                "status",
                "assignee",
                "duedate",
                "fixVersions",
                "parent",
                "resolutiondate",
            ],
            max_results: 100,
            next_page_token,
        };
        self.call(|| self.http.post(&url).json(&body)).await
    }

    pub async fn changelog(&self, key: &str, start_at: usize) -> Result<ChangelogPage, JiraError> {
        let url = format!(
            "{}/rest/api/3/issue/{key}/changelog?startAt={start_at}&maxResults=100",
            self.base_url
        );
        self.call(|| self.http.get(&url)).await
    }

    pub async fn myself(&self) -> Result<String, JiraError> {
        let url = format!("{}/rest/api/3/myself", self.base_url);
        let myself: Myself = self.call(|| self.http.get(&url)).await?;
        Ok(myself.display_name)
    }
}
