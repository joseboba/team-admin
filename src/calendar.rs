use sqlx::PgPool;
use time::{Date, Duration, Month as CalendarMonth, Weekday};

use crate::error::AppError;

const MONTH_NAMES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

const MAX_MARKS: usize = 3;

pub struct Month {
    pub first: Date,
    pub last: Date,
    pub key: String,
    pub label: String,
    pub title: String,
    pub prev: String,
    pub next: String,
    pub numbers: Vec<u8>,
}

pub struct Cell {
    pub class: &'static str,
    pub text: String,
    pub title: String,
}

pub struct Mark {
    pub tone: &'static str,
    pub text: String,
    pub title: String,
}

impl Mark {
    pub fn new(tone: &'static str, text: String) -> Mark {
        Mark {
            tone,
            title: text.clone(),
            text,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Dates {
    year: i32,
}

pub struct Day {
    pub number: u8,
    pub filler: bool,
    pub weekend: bool,
    pub today: bool,
    pub marks: Vec<Mark>,
}

pub struct GridRow {
    pub label: String,
    pub cells: Vec<Cell>,
}

pub fn month_key(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), u8::from(date.month()))
}

fn day_and_month(date: Date) -> String {
    format!(
        "{} {}",
        date.day(),
        &MONTH_NAMES[usize::from(u8::from(date.month())) - 1][..3]
    )
}

impl Dates {
    pub fn new(today: Date) -> Dates {
        Dates { year: today.year() }
    }

    pub async fn load(pool: &PgPool) -> Result<Dates, AppError> {
        Ok(Dates::new(today(pool).await?))
    }

    pub fn day(self, date: Date) -> String {
        if date.year() == self.year {
            day_and_month(date)
        } else {
            format!("{} {}", day_and_month(date), date.year())
        }
    }

    pub fn range(self, start: Date, end: Date) -> String {
        if start == end {
            self.day(start)
        } else if start.year() == end.year() && start.month() == end.month() {
            format!("{} al {}", start.day(), self.day(end))
        } else if start.year() == end.year() {
            format!("{} al {}", day_and_month(start), self.day(end))
        } else {
            format!(
                "{} {} al {} {}",
                day_and_month(start),
                start.year(),
                day_and_month(end),
                end.year()
            )
        }
    }
}

pub fn short_name(name: &str) -> String {
    let mut words = name.split_whitespace();
    let first = words.next().unwrap_or_default();
    match words.next().and_then(|word| word.chars().next()) {
        Some(initial) => format!("{first} {}.", initial.to_uppercase()),
        None => first.to_string(),
    }
}

fn cap_marks(mut marks: Vec<Mark>) -> Vec<Mark> {
    if marks.len() > MAX_MARKS {
        let hidden = marks.split_off(MAX_MARKS);
        marks.push(Mark::new("is-neutral", format!("+{} más", hidden.len())));
    }
    marks
}

pub fn is_weekend(date: Date) -> bool {
    matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday)
}

pub async fn today(pool: &PgPool) -> Result<Date, AppError> {
    Ok(sqlx::query_scalar("select current_date")
        .fetch_one(pool)
        .await?)
}

impl Month {
    pub fn of(date: Date) -> Result<Month, AppError> {
        let invalid = |_| AppError::Internal("calendar date out of range".to_string());
        let first = date.replace_day(1).map_err(invalid)?;
        let last = first
            .replace_day(first.month().length(first.year()))
            .map_err(invalid)?;
        let numbers = (1..=last.day()).collect();
        let name = MONTH_NAMES[usize::from(u8::from(first.month())) - 1];
        let mut initial = name.chars();
        let capitalized: String = initial
            .next()
            .map(|letter| letter.to_uppercase().chain(initial).collect())
            .unwrap_or_default();
        Ok(Month {
            title: format!("{capitalized} {}", first.year()),
            first,
            last,
            key: month_key(first),
            label: format!(
                "{} de {}",
                MONTH_NAMES[usize::from(u8::from(first.month())) - 1],
                first.year()
            ),
            prev: month_key(first - Duration::days(1)),
            next: month_key(last + Duration::days(1)),
            numbers,
        })
    }

    pub fn parse(value: &str) -> Result<Month, AppError> {
        let invalid = || AppError::Validation("El mes no es válido, usa AAAA-MM".to_string());
        let (year, month) = value.trim().split_once('-').ok_or_else(invalid)?;
        let year: i32 = year.parse().map_err(|_| invalid())?;
        let month: u8 = month.parse().map_err(|_| invalid())?;
        let month = CalendarMonth::try_from(month).map_err(|_| invalid())?;
        let first = Date::from_calendar_date(year, month, 1).map_err(|_| invalid())?;
        Month::of(first)
    }

    pub fn from_query(value: Option<&str>, today: Date) -> Result<Month, AppError> {
        match value {
            Some(value) if !value.trim().is_empty() => Month::parse(value),
            _ => Month::of(today),
        }
    }

    pub fn days(&self) -> impl Iterator<Item = Date> + '_ {
        self.numbers
            .iter()
            .filter_map(|day| self.first.replace_day(*day).ok())
    }

    pub fn layout(&self, today: Date, marks: impl Fn(Date) -> Vec<Mark>) -> Vec<Day> {
        let offset = self.first.weekday().number_days_from_monday();
        let fillers = (0..offset).map(|_| Day {
            number: 0,
            filler: true,
            weekend: false,
            today: false,
            marks: Vec::new(),
        });
        let days = self.days().map(|date| Day {
            number: date.day(),
            filler: false,
            weekend: is_weekend(date),
            today: date == today,
            marks: cap_marks(marks(date)),
        });
        fillers.chain(days).collect()
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::{Dates, short_name};

    fn dates() -> Dates {
        Dates::new(date!(2026 - 12 - 19))
    }

    #[test]
    fn single_day_omits_the_current_year() {
        assert_eq!(dates().day(date!(2026 - 12 - 14)), "14 dic");
        assert_eq!(dates().day(date!(2026 - 01 - 02)), "2 ene");
    }

    #[test]
    fn other_years_are_appended() {
        assert_eq!(dates().day(date!(2025 - 12 - 14)), "14 dic 2025");
    }

    #[test]
    fn range_within_a_month_names_the_month_once() {
        assert_eq!(
            dates().range(date!(2026 - 12 - 14), date!(2026 - 12 - 17)),
            "14 al 17 dic"
        );
        assert_eq!(
            dates().range(date!(2025 - 12 - 14), date!(2025 - 12 - 17)),
            "14 al 17 dic 2025"
        );
    }

    #[test]
    fn range_across_months_and_years() {
        assert_eq!(
            dates().range(date!(2026 - 11 - 28), date!(2026 - 12 - 2)),
            "28 nov al 2 dic"
        );
        assert_eq!(
            dates().range(date!(2026 - 12 - 28), date!(2027 - 01 - 02)),
            "28 dic 2026 al 2 ene 2027"
        );
    }

    #[test]
    fn range_of_one_day_is_a_day() {
        assert_eq!(
            dates().range(date!(2026 - 12 - 14), date!(2026 - 12 - 14)),
            "14 dic"
        );
    }

    #[test]
    fn short_name_uses_first_name_and_surname_initial() {
        assert_eq!(short_name("Ana Martinez"), "Ana M.");
        assert_eq!(short_name("luis perez"), "luis P.");
        assert_eq!(short_name("Ana"), "Ana");
    }
}
