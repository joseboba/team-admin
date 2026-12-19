use serde::Deserialize;
use time::Date;
use time::macros::format_description;

#[derive(Debug, Deserialize)]
pub struct SearchPage {
    pub issues: Vec<Issue>,
    #[serde(rename = "nextPageToken")]
    pub next_page_token: Option<String>,
    #[serde(rename = "isLast")]
    pub is_last: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct Issue {
    pub key: String,
    pub fields: Fields,
}

#[derive(Debug, Deserialize)]
pub struct Fields {
    #[serde(default)]
    pub summary: String,
    pub status: Status,
    pub assignee: Option<Assignee>,
    pub duedate: Option<String>,
    #[serde(rename = "fixVersions", default)]
    pub fix_versions: Vec<FixVersion>,
    pub parent: Option<Parent>,
    pub resolutiondate: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Status {
    pub name: String,
    #[serde(rename = "statusCategory")]
    pub category: Option<StatusCategory>,
}

#[derive(Debug, Deserialize)]
pub struct StatusCategory {
    pub key: String,
}

#[derive(Debug, Deserialize)]
pub struct Assignee {
    #[serde(rename = "accountId")]
    pub account_id: String,
}

#[derive(Debug, Deserialize)]
pub struct FixVersion {
    pub id: String,
    pub name: String,
    #[serde(rename = "releaseDate")]
    pub release_date: Option<String>,
    pub released: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct Parent {
    pub key: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangelogPage {
    #[serde(default)]
    pub values: Vec<History>,
    #[serde(rename = "isLast")]
    pub is_last: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct History {
    pub created: String,
    #[serde(default)]
    pub items: Vec<ChangeItem>,
}

#[derive(Debug, Deserialize)]
pub struct ChangeItem {
    pub field: String,
    #[serde(rename = "toString")]
    pub to_string: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct StatusConfig {
    pub review: Vec<String>,
    pub delivered: Vec<String>,
    pub cancelled: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRecord {
    pub id: String,
    pub name: String,
    pub target_date: Option<Date>,
    pub released_at: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRecord {
    pub key: String,
    pub title: String,
    pub jira_status: String,
    pub status: &'static str,
    pub due_date: Option<Date>,
    pub account_id: Option<String>,
    pub parent_key: Option<String>,
    pub version: Option<VersionRecord>,
    pub resolution: Option<String>,
}

fn parse_day(value: &str) -> Option<Date> {
    Date::parse(value.trim(), format_description!("[year]-[month]-[day]")).ok()
}

fn contains(list: &[String], name: &str) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}

pub fn map_status(status: &Status, config: &StatusConfig) -> &'static str {
    let category = status
        .category
        .as_ref()
        .map(|category| category.key.as_str());
    if contains(&config.cancelled, &status.name) {
        "cancelled"
    } else if contains(&config.delivered, &status.name) || category == Some("done") {
        "delivered"
    } else if contains(&config.review, &status.name) {
        "in_review"
    } else if category == Some("indeterminate") {
        "in_progress"
    } else {
        "todo"
    }
}

pub fn map_issue(issue: &Issue, config: &StatusConfig) -> IssueRecord {
    let fields = &issue.fields;
    IssueRecord {
        key: issue.key.clone(),
        title: fields.summary.trim().to_string(),
        jira_status: fields.status.name.clone(),
        status: map_status(&fields.status, config),
        due_date: fields.duedate.as_deref().and_then(parse_day),
        account_id: fields
            .assignee
            .as_ref()
            .map(|assignee| assignee.account_id.clone()),
        parent_key: fields.parent.as_ref().map(|parent| parent.key.clone()),
        version: fields.fix_versions.first().map(|version| {
            let release_day = version.release_date.as_deref().and_then(parse_day);
            VersionRecord {
                id: version.id.clone(),
                name: version.name.clone(),
                target_date: release_day,
                released_at: release_day.filter(|_| version.released == Some(true)),
            }
        }),
        resolution: fields.resolutiondate.clone(),
    }
}

pub fn delivered_at(
    histories: &[History],
    config: &StatusConfig,
    current_status: &str,
) -> Option<String> {
    histories
        .iter()
        .find(|history| {
            history.items.iter().any(|item| {
                item.field == "status"
                    && item.to_string.as_deref().is_some_and(|name| {
                        contains(&config.delivered, name) || name == current_status
                    })
            })
        })
        .map(|history| history.created.clone())
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn config() -> StatusConfig {
        StatusConfig {
            review: vec!["Code Review".to_string()],
            delivered: vec!["Listo para QA".to_string()],
            cancelled: vec!["Descartado".to_string()],
        }
    }

    fn issue(status: &str, category: &str) -> Issue {
        serde_json::from_value(serde_json::json!({
            "key": "DEV-1",
            "fields": {
                "summary": "  Titulo  ",
                "status": {"name": status, "statusCategory": {"key": category}},
                "assignee": {"accountId": "acc-1"},
                "duedate": "2027-01-15",
                "fixVersions": [
                    {"id": "10", "name": "1.0", "releaseDate": "2027-02-01", "released": true},
                    {"id": "11", "name": "1.1"}
                ],
                "parent": {"key": "DEV-100"},
                "resolutiondate": "2027-01-10T14:30:00.000-0600"
            }
        }))
        .unwrap()
    }

    #[test]
    fn maps_every_status_by_configuration_then_category() {
        let config = config();
        let cases = [
            ("Descartado", "done", "cancelled"),
            ("Listo para QA", "indeterminate", "delivered"),
            ("Hecho", "done", "delivered"),
            ("Code Review", "indeterminate", "in_review"),
            ("En curso", "indeterminate", "in_progress"),
            ("Por hacer", "new", "todo"),
        ];
        for (name, category, expected) in cases {
            assert_eq!(map_issue(&issue(name, category), &config).status, expected);
        }
    }

    #[test]
    fn maps_fields() {
        let record = map_issue(&issue("En curso", "indeterminate"), &config());
        assert_eq!(record.key, "DEV-1");
        assert_eq!(record.title, "Titulo");
        assert_eq!(record.jira_status, "En curso");
        assert_eq!(record.due_date, Some(date!(2027 - 01 - 15)));
        assert_eq!(record.account_id.as_deref(), Some("acc-1"));
        assert_eq!(record.parent_key.as_deref(), Some("DEV-100"));
        assert_eq!(
            record.version,
            Some(VersionRecord {
                id: "10".to_string(),
                name: "1.0".to_string(),
                target_date: Some(date!(2027 - 02 - 01)),
                released_at: Some(date!(2027 - 02 - 01)),
            })
        );
    }

    #[test]
    fn tolerates_missing_optional_fields() {
        let bare: Issue = serde_json::from_value(serde_json::json!({
            "key": "DEV-2",
            "fields": {"summary": "x", "status": {"name": "Nuevo"}}
        }))
        .unwrap();
        let record = map_issue(&bare, &config());
        assert_eq!(record.status, "todo");
        assert!(record.due_date.is_none() && record.account_id.is_none());
        assert!(record.version.is_none() && record.parent_key.is_none());
    }

    #[test]
    fn unreleased_version_has_no_release_day() {
        let mut value = issue("Hecho", "done");
        value.fields.fix_versions[0].released = Some(false);
        let record = map_issue(&value, &config());
        let version = record.version.unwrap();
        assert_eq!(version.target_date, Some(date!(2027 - 02 - 01)));
        assert_eq!(version.released_at, None);
    }

    #[test]
    fn ignores_an_unparseable_due_date() {
        let mut value = issue("Hecho", "done");
        value.fields.duedate = Some("soon".to_string());
        assert_eq!(map_issue(&value, &config()).due_date, None);
    }

    #[test]
    fn delivered_at_picks_the_first_matching_transition() {
        let histories: Vec<History> = serde_json::from_value(serde_json::json!([
            {"created": "2027-01-05T09:00:00.000-0600", "items": [{"field": "status", "toString": "En curso"}]},
            {"created": "2027-01-08T10:00:00.000-0600", "items": [{"field": "assignee", "toString": "Ana"}]},
            {"created": "2027-01-09T11:00:00.000-0600", "items": [{"field": "status", "toString": "Listo para QA"}]},
            {"created": "2027-01-12T11:00:00.000-0600", "items": [{"field": "status", "toString": "Hecho"}]}
        ]))
        .unwrap();
        assert_eq!(
            delivered_at(&histories, &config(), "Hecho").as_deref(),
            Some("2027-01-09T11:00:00.000-0600")
        );
        assert_eq!(
            delivered_at(&histories, &StatusConfig::default(), "Hecho").as_deref(),
            Some("2027-01-12T11:00:00.000-0600")
        );
        assert_eq!(
            delivered_at(&histories, &StatusConfig::default(), "Otro"),
            None
        );
    }
}
