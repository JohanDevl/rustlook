//! Local search: instant, offline, on the FTS5 index.
//!
//! A query is free words plus operators: `from:`, `to:`, `subject:`, `has:attachment`,
//! `is:unread`, `is:read`, `is:flagged`, `before:` and `after:` (dates as `2026-12-31` or
//! `31/12/2026`). Words match by prefix and all of them must match. Accents and case are
//! ignored by the index.

use rusqlite::params_from_iter;
use rusqlite::types::Value;

use crate::error::Result;
use crate::messages::{COLUMNS_QUALIFIED, MESSAGE_COLUMN_COUNT, message_from};
use crate::models::Message;
use crate::store::Store;

/// Wrapped around each match in [`SearchHit::subject`] and [`SearchHit::snippet`].
pub const HIGHLIGHT_START: char = '\u{1}';
pub const HIGHLIGHT_END: char = '\u{2}';

const SNIPPET_TOKENS: u32 = 16;
const MILLIS_PER_DAY: i64 = 86_400_000;

/// Where a word has to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Anywhere,
    From,
    To,
    Subject,
}

impl Field {
    /// The column filter of the FTS5 query.
    fn column(self) -> &'static str {
        match self {
            Field::Anywhere => "",
            Field::From => "sender : ",
            Field::To => "recipients : ",
            Field::Subject => "subject : ",
        }
    }
}

/// A parsed search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Words and phrases, each with the field it has to match in.
    pub terms: Vec<(Field, String)>,
    pub has_attachment: bool,
    /// `Some(true)` for `is:read`, `Some(false)` for `is:unread`.
    pub read: Option<bool>,
    pub flagged: bool,
    /// Received strictly before this instant (Unix milliseconds).
    pub before: Option<i64>,
    /// Received at or after this instant.
    pub after: Option<i64>,
}

impl SearchQuery {
    /// Parses what the user typed. `utc_offset_minutes` is the local time zone, so that
    /// `before:` and `after:` cut at local midnight.
    pub fn parse(text: &str, utc_offset_minutes: i32) -> SearchQuery {
        let mut query = SearchQuery::default();
        for word in split_words(text) {
            let (operator, value) = match word.split_once(':') {
                Some((operator, value)) if !value.is_empty() => {
                    (operator.to_lowercase(), unquote(value))
                }
                _ => (String::new(), unquote(&word)),
            };
            let midnight = |value: &str| {
                parse_date(value)
                    .map(|days| days * MILLIS_PER_DAY - i64::from(utc_offset_minutes) * 60_000)
            };
            match (operator.as_str(), value.to_lowercase().as_str()) {
                ("from", _) => query.terms.push((Field::From, value)),
                ("to", _) => query.terms.push((Field::To, value)),
                ("subject", _) => query.terms.push((Field::Subject, value)),
                ("has", "attachment" | "attachments") => query.has_attachment = true,
                ("is", "unread") => query.read = Some(false),
                ("is", "read") => query.read = Some(true),
                ("is", "flagged") => query.flagged = true,
                ("before", date) if midnight(date).is_some() => query.before = midnight(date),
                ("after", date) if midnight(date).is_some() => query.after = midnight(date),
                // Not an operator after all: search for the word as typed.
                _ => query.terms.push((Field::Anywhere, unquote(&word))),
            }
        }
        query
            .terms
            .retain(|(_, term)| term.chars().any(char::is_alphanumeric));
        query
    }

    pub fn is_empty(&self) -> bool {
        *self == SearchQuery::default()
    }

    /// The words to highlight in an opened message.
    pub fn highlight_terms(&self) -> Vec<&str> {
        self.terms.iter().map(|(_, term)| term.as_str()).collect()
    }

    /// The FTS5 expression: every term as a quoted prefix phrase, all required.
    fn match_expression(&self) -> Option<String> {
        let terms: Vec<String> = self
            .terms
            .iter()
            .map(|(field, term)| format!("{}\"{}\"*", field.column(), term.replace('"', "\"\"")))
            .collect();
        (!terms.is_empty()).then(|| terms.join(" AND "))
    }
}

/// Splits on spaces, keeping `"quoted phrases"` together, also after an operator.
fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for character in text.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                current.push(character);
            }
            character if character.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            character => current.push(character),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn unquote(text: &str) -> String {
    text.replace('"', "").trim().to_owned()
}

/// Days since 1970-01-01 for `YYYY-MM-DD` or `DD/MM/YYYY`.
fn parse_date(text: &str) -> Option<i64> {
    let numbers = |separator: char| -> Option<Vec<i64>> {
        let parts: Vec<i64> = text
            .split(separator)
            .map(|part| part.parse::<i64>().ok())
            .collect::<Option<_>>()?;
        (parts.len() == 3).then_some(parts)
    };
    let (year, month, day) = if let Some(parts) = numbers('-') {
        (parts[0], parts[1], parts[2])
    } else {
        let parts = numbers('/')?;
        (parts[2], parts[1], parts[0])
    };
    let valid = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day);
    valid.then(|| days_from_civil(year, month, day))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A message found by the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub message: Message,
    /// The subject with matches between [`HIGHLIGHT_START`] and [`HIGHLIGHT_END`].
    pub subject: String,
    /// An excerpt of the body around the first match, marked the same way. Empty when the
    /// query has no words.
    pub snippet: String,
}

impl Store {
    /// Messages of the account matching `query`, newest first. `folder_id` limits the search
    /// to one folder. An empty query finds nothing.
    pub fn search(
        &self,
        account_id: i64,
        folder_id: Option<i64>,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let expression = query.match_expression();
        let mut conditions = vec!["m.account_id = ?".to_owned()];
        let mut values: Vec<Value> = vec![account_id.into()];
        if let Some(expression) = &expression {
            conditions.push("messages_fts MATCH ?".to_owned());
            values.push(expression.clone().into());
        }
        if let Some(folder_id) = folder_id {
            conditions.push("m.folder_id = ?".to_owned());
            values.push(folder_id.into());
        }
        if query.has_attachment {
            conditions.push("m.has_attachments = 1".to_owned());
        }
        if let Some(read) = query.read {
            conditions.push("m.is_read = ?".to_owned());
            values.push(read.into());
        }
        if query.flagged {
            conditions.push("m.is_flagged = 1".to_owned());
        }
        if let Some(before) = query.before {
            conditions.push("m.received_at < ?".to_owned());
            values.push(before.into());
        }
        if let Some(after) = query.after {
            conditions.push("m.received_at >= ?".to_owned());
            values.push(after.into());
        }
        values.push((limit as i64).into());
        let (start, end) = (HIGHLIGHT_START as u32, HIGHLIGHT_END as u32);
        let sql = if expression.is_some() {
            format!(
                "SELECT {COLUMNS_QUALIFIED},
                        highlight(messages_fts, 0, char({start}), char({end})),
                        snippet(messages_fts, 3, char({start}), char({end}), '…', {SNIPPET_TOKENS})
                 FROM messages_fts JOIN messages m ON m.id = messages_fts.rowid
                 WHERE {}
                 ORDER BY m.received_at IS NULL, m.received_at DESC, m.id DESC LIMIT ?",
                conditions.join(" AND ")
            )
        } else {
            format!(
                "SELECT {COLUMNS_QUALIFIED}, m.subject, ''
                 FROM messages m
                 WHERE {}
                 ORDER BY m.received_at IS NULL, m.received_at DESC, m.id DESC LIMIT ?",
                conditions.join(" AND ")
            )
        };
        let connection = self.lock()?;
        let mut statement = connection.prepare_cached(&sql)?;
        let hits = statement
            .query_map(params_from_iter(values), |row| {
                Ok(SearchHit {
                    message: message_from(row)?,
                    subject: row.get(MESSAGE_COLUMN_COUNT)?,
                    snippet: row.get(MESSAGE_COLUMN_COUNT + 1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> SearchQuery {
        SearchQuery::parse(text, 0)
    }

    #[test]
    fn free_words_and_phrases() {
        let query = parse("budget  \"quarterly numbers\" ");
        assert_eq!(
            query.terms,
            vec![
                (Field::Anywhere, "budget".to_owned()),
                (Field::Anywhere, "quarterly numbers".to_owned()),
            ]
        );
        assert_eq!(
            query.match_expression().as_deref(),
            Some("\"budget\"* AND \"quarterly numbers\"*")
        );
    }

    #[test]
    fn field_operators() {
        let query = parse("from:ada to:grace subject:\"release plan\" FROM:lovelace");
        assert_eq!(
            query.terms,
            vec![
                (Field::From, "ada".to_owned()),
                (Field::To, "grace".to_owned()),
                (Field::Subject, "release plan".to_owned()),
                (Field::From, "lovelace".to_owned()),
            ]
        );
        assert_eq!(
            query.match_expression().as_deref(),
            Some(
                "sender : \"ada\"* AND recipients : \"grace\"* AND subject : \"release plan\"* AND sender : \"lovelace\"*"
            )
        );
    }

    #[test]
    fn flags() {
        let query = parse("has:attachment is:unread is:flagged");
        assert!(query.has_attachment);
        assert_eq!(query.read, Some(false));
        assert!(query.flagged);
        assert!(query.terms.is_empty());
        assert_eq!(query.match_expression(), None);
        assert_eq!(parse("is:read").read, Some(true));
        assert!(parse("HAS:Attachments").has_attachment);
    }

    #[test]
    fn dates_cut_at_local_midnight() {
        let utc = parse("after:2026-12-01 before:31/12/2026");
        assert_eq!(utc.after, Some(1_796_083_200_000));
        assert_eq!(utc.before, Some(1_796_083_200_000 + 30 * MILLIS_PER_DAY));
        // In Paris (UTC+1) the first of December starts an hour earlier in UTC.
        let paris = SearchQuery::parse("after:2026-12-01", 60);
        assert_eq!(paris.after, Some(1_796_083_200_000 - 3_600_000));
    }

    #[test]
    fn the_epoch_and_leap_days() {
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(parse_date("2024-02-29"), Some(19_782));
        assert_eq!(parse_date("2023-02-29"), None);
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(parse_date("1/2"), None);
    }

    #[test]
    fn what_is_not_an_operator_is_searched_as_typed() {
        let query = parse("before:soon is:urgent re: https://example.com/x foo:bar");
        assert_eq!(query.before, None);
        assert_eq!(
            query.highlight_terms(),
            vec![
                "before:soon",
                "is:urgent",
                "re:",
                "https://example.com/x",
                "foo:bar"
            ]
        );
    }

    #[test]
    fn quotes_cannot_break_out_of_the_fts_expression() {
        let query = parse("a\"b OR c\" \"un\"closed NEAR(x)");
        let expression = query.match_expression().unwrap();
        // Every term is a quoted string: the number of quotes is even and no operator is bare.
        assert_eq!(expression.matches('"').count() % 2, 0, "{expression}");
        assert!(!expression.contains(" OR c\" AND"), "{expression}");
    }

    #[test]
    fn punctuation_alone_is_dropped_and_nothing_left_is_empty() {
        assert!(parse("  ").is_empty());
        assert!(parse("- ! \"\" ...").is_empty());
        assert!(!parse("is:unread").is_empty());
    }
}
