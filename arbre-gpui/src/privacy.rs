//! Who may still be alive, and whether a text names them. Shared by every
//! export: GEDCOM, HTML atlas and SVG fan.

use std::collections::{BTreeSet, HashMap};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::services::SimpleDateTime;

const LIVING_WINDOW_YEARS: i32 = 111;

/// People born before this year are not presumed to be alive.
pub fn birth_cutoff() -> i32 {
    SimpleDateTime::now_utc().year - LIVING_WINDOW_YEARS
}

/// What the notes and events of one person say about them being alive.
pub struct LifeStatus {
    pub birth_year: Option<i32>,
    /// Notes ask to keep the person private, and no death is recorded.
    pub marked_private: bool,
    /// No death, and a birth that is recent or undated, or a private mark.
    pub maybe_living: bool,
}

/// `events` gives the kind and date of each event.
pub fn life_status<'a>(
    notes: Option<&str>,
    events: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    cutoff: i32,
) -> LifeStatus {
    let mut has_death = false;
    let mut birth_year: Option<i32> = None;
    for (kind, date) in events {
        match kind {
            "décès" | "inhumation" | "succession" | "death" | "burial" => has_death = true,
            "naissance" | "baptême" | "birth" => {
                let year = date.and_then(extract_year);
                birth_year = birth_year.into_iter().chain(year).min();
            }
            _ => {}
        }
    }
    let marked_private = !has_death
        && notes.is_some_and(|notes| {
            let folded = fold(notes);
            folded.contains("[prive") || folded.contains("#apriv")
        });
    LifeStatus {
        birth_year,
        marked_private,
        maybe_living: marked_private
            || (!has_death && birth_year.is_none_or(|year| year >= cutoff)),
    }
}

/// Names to look for in texts, whatever their case, accents and punctuation.
#[derive(Default)]
pub struct NamePhrases {
    /// First word of a name → names, as « word word » between two spaces.
    by_first_word: HashMap<String, Vec<String>>,
}

impl NamePhrases {
    /// `people` gives the full name, given names and surname of each person.
    pub fn new<'a>(
        people: impl Iterator<Item = (&'a str, Option<&'a str>, Option<&'a str>)>,
    ) -> Self {
        let mut phrases = BTreeSet::new();
        for (full_name, given, surname) in people {
            let full = flatten(full_name);
            if full.contains(' ') {
                phrases.insert(full);
            }
            let given = flatten(given.unwrap_or_default());
            let surname = flatten(surname.unwrap_or_default());
            if let Some(first) = given.split(' ').next().filter(|first| !first.is_empty())
                && !surname.is_empty()
            {
                for given in [given.as_str(), first] {
                    phrases.insert(format!("{given} {surname}"));
                    phrases.insert(format!("{surname} {given}"));
                }
            }
        }
        let mut by_first_word: HashMap<String, Vec<String>> = HashMap::new();
        for phrase in phrases {
            let first = phrase.split(' ').next().unwrap_or_default().to_string();
            by_first_word
                .entry(first)
                .or_default()
                .push(format!(" {phrase} "));
        }
        Self { by_first_word }
    }

    pub fn is_empty(&self) -> bool {
        self.by_first_word.is_empty()
    }

    /// First of these names written in `text`, as whole words.
    pub fn find(&self, text: &str) -> Option<&str> {
        if self.is_empty() || text.is_empty() {
            return None;
        }
        let padded = format!(" {} ", flatten(text));
        padded.match_indices(' ').find_map(|(start, _)| {
            let rest = &padded[start..];
            let word = rest[1..].split(' ').next()?;
            self.by_first_word
                .get(word)?
                .iter()
                .find(|phrase| rest.starts_with(phrase.as_str()))
                .map(|phrase| phrase.trim())
        })
    }

    pub fn found_in(&self, text: &str) -> bool {
        self.find(text).is_some()
    }
}

/// Lower case, without accents.
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Folded words separated by one space, without punctuation.
fn flatten(text: &str) -> String {
    fold(text)
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// First isolated four-digit year that makes sense, else the date is unknown.
fn extract_year(date: &str) -> Option<i32> {
    date.split(|ch: char| !ch.is_ascii_digit())
        .filter(|digits| digits.len() == 4)
        .filter_map(|digits| digits.parse().ok())
        .find(|year| (1000..=2100).contains(year))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_as_whole_words_in_both_orders() {
        let people = [("Hélène Marie DUPONT", Some("Hélène Marie"), Some("DUPONT"))];
        let phrases = NamePhrases::new(people.into_iter());
        for text in [
            "Dupont, Helene",
            "fille d’HÉLÈNE DUPONT.",
            "x/helene-marie_dupont.jpg",
        ] {
            assert!(phrases.found_in(text), "{text}");
        }
        for text in ["Hélène Dupontel", "Dupont", ""] {
            assert!(!phrases.found_in(text), "{text}");
        }
        assert!(!NamePhrases::default().found_in("Hélène Dupont"));
    }

    #[test]
    fn a_malformed_year_never_makes_someone_old() {
        let status = |date| life_status(None, [("naissance", Some(date))].into_iter(), 1915);
        assert!(!status("12 MAR 1840").maybe_living);
        assert!(status("18401").maybe_living);
        assert!(status("2001").maybe_living);
    }
}
