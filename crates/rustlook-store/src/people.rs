//! The people of a mailbox: who wrote to its owner and whom the owner wrote to. This is what
//! the recipient fields of a new message complete from, without any network.

use rusqlite::params;

use crate::error::Result;
use crate::models::Recipient;
use crate::store::Store;

/// A mail the owner sent counts more than one received: those are the people written to.
const SENT_WEIGHT: i64 = 3;

/// A character in lower case and without the accents of Western European languages, so
/// that `helene` finds `Hélène`. Always one character for one, so positions stay aligned.
pub fn fold_char(character: char) -> char {
    match character.to_lowercase().next().unwrap_or(character) {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// `text` folded character by character with [`fold_char`].
pub fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// Whether `typed` (already folded) is found in the name or in the address, at the start of
/// a word: `tur` finds `Alan Turing`, `example.org` finds `helene@example.org`.
fn matches(person: &Recipient, typed: &str) -> bool {
    let at_a_word = |text: &str| {
        let folded = fold(text);
        let mut after_separator = true;
        folded.char_indices().any(|(index, character)| {
            let starts_word = after_separator && character.is_alphanumeric();
            after_separator = !character.is_alphanumeric();
            starts_word && folded[index..].starts_with(typed)
        })
    };
    at_a_word(&person.name) || at_a_word(&person.address)
}

impl Store {
    /// The people of the mailbox whose name or address starts with `text`, the most written
    /// to first. Several words must all match. An empty text gives the most frequent people.
    pub fn people(&self, account_id: i64, text: &str, limit: usize) -> Result<Vec<Recipient>> {
        let typed: Vec<String> = fold(text)
            .split(|character: char| character.is_whitespace() || character == ',')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        let connection = self.lock()?;
        // With `max(at)`, SQLite takes `name` from the row that has it: the latest spelling.
        let mut statement = connection.prepare(
            "WITH seen (name, address, at, weight) AS (
                 SELECT sender_name, sender_address, coalesce(received_at, sent_at, 0), 1
                 FROM messages WHERE account_id = ?1
                 UNION ALL
                 SELECT json_extract(person.value, '$.name'),
                        json_extract(person.value, '$.address'),
                        coalesce(m.sent_at, m.received_at, 0),
                        CASE WHEN f.kind = 'sent' THEN ?2 ELSE 1 END
                 FROM messages m
                 JOIN folders f ON f.id = m.folder_id,
                      json_each(m.to_json || '') AS person
                 WHERE m.account_id = ?1
                 UNION ALL
                 SELECT json_extract(person.value, '$.name'),
                        json_extract(person.value, '$.address'),
                        coalesce(m.sent_at, m.received_at, 0),
                        CASE WHEN f.kind = 'sent' THEN ?2 ELSE 1 END
                 FROM messages m
                 JOIN folders f ON f.id = m.folder_id,
                      json_each(m.cc_json || '') AS person
                 WHERE m.account_id = ?1
             )
             SELECT name, lower(address), sum(weight) AS score, max(at) AS latest
             FROM seen
             WHERE coalesce(address, '') != ''
             GROUP BY lower(address)
             ORDER BY score DESC, latest DESC, lower(address)",
        )?;
        let people = statement
            .query_map(params![account_id, SENT_WEIGHT], |row| {
                Ok(Recipient {
                    name: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    address: row.get(1)?,
                })
            })?
            .filter_map(|person| match person {
                Ok(person) if typed.iter().all(|word| matches(&person, word)) => Some(Ok(person)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .take(limit)
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(people)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_drops_case_and_accents() {
        assert_eq!(fold("Hélène DUPONT-Çelik"), "helene dupont-celik");
    }

    #[test]
    fn a_person_matches_by_any_word_of_the_name_or_of_the_address() {
        let person = Recipient::new("Hélène de La Tour", "h.latour@example.com");
        for typed in [
            "hel",
            "tour",
            "la",
            "h.l",
            "latour",
            "example",
            "example.com",
            "la tour",
        ] {
            assert!(matches(&person, typed), "{typed}");
        }
        for typed in ["elene", "our", "xample"] {
            assert!(!matches(&person, typed), "{typed}");
        }
    }
}
