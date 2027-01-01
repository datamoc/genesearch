//! Places with a history and the stories shared by several people
//! (schema v0.15.0). Databases without these tables load as an empty chronicle.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use rusqlite::{Connection, Row};

use crate::model::{Evidence, PersonId, extract_year, normalize, sqlite_object_exists};

/// What a proof or an image is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Place(i64),
    Story(i64),
    /// Someone's part in a story (`story_people.id`).
    Participation(i64),
    /// Someone's tie to a place (`person_places.id`).
    Stay(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub parent: Option<i64>,
    pub address: Option<String>,
    pub history: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Story {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub date: Option<String>,
    pub narrative: Option<String>,
    pub parent: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Participation {
    pub id: i64,
    pub story_id: i64,
    pub person_id: PersonId,
    pub role: String,
}

/// A place a story goes through, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub story_id: i64,
    pub place_id: i64,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stay {
    pub id: i64,
    pub person_id: PersonId,
    pub place_id: i64,
    pub role: String,
    pub date: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Illustration {
    /// Relative to the folder of the database.
    pub file: String,
    pub caption: Option<String>,
}

#[derive(Default)]
pub struct Chronicle {
    /// Whether the database has the v0.15.0 tables.
    pub available: bool,
    places: BTreeMap<i64, Place>,
    stories: BTreeMap<i64, Story>,
    participations: Vec<Participation>,
    steps: Vec<Step>,
    stays: Vec<Stay>,
    /// Personal events tied to a place: person and event.
    place_events: HashMap<i64, Vec<(PersonId, i64)>>,
    /// Personal events told by a story.
    story_events: HashMap<i64, Vec<(PersonId, i64)>>,
    proofs: HashMap<Subject, Vec<Evidence>>,
    images: HashMap<Subject, Vec<Illustration>>,
}

/// Year, month and day to sort by. Undated things come last, and a bare year
/// comes before its dated days.
pub type DateKey = (i32, u8, u8);

/// Reads the first date of « 16 AUG 1579 », « 1579-08-16 », « vers 1620 »…
pub fn date_key(date: Option<&str>) -> DateKey {
    let Some((text, year)) = date.and_then(|text| Some((text, extract_year(text)?))) else {
        return (i32::MAX, 0, 0);
    };
    let words: Vec<String> = text
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(normalize)
        .collect();
    let Some(at) = words.iter().position(|word| word.parse() == Ok(year)) else {
        return (year, 0, 0);
    };
    let number = |index: usize, max: u8| {
        let value = words.get(index)?.parse::<u8>().ok()?;
        (1..=max).contains(&value).then_some(value)
    };
    // ISO dates start with the year; the others end with it.
    if at == 0 && text.trim_start().get(4..5) == Some("-") {
        let month = number(1, 12).unwrap_or(0);
        return (
            year,
            month,
            if month > 0 {
                number(2, 31).unwrap_or(0)
            } else {
                0
            },
        );
    }
    let month = at
        .checked_sub(1)
        .and_then(|index| month_number(&words[index]));
    let day = at.checked_sub(2).and_then(|index| number(index, 31));
    match month {
        Some(month) => (year, month, day.unwrap_or(0)),
        None => (year, 0, 0),
    }
}

/// GEDCOM (`AUG`) and French month names, already without accents.
fn month_number(word: &str) -> Option<u8> {
    const PREFIXES: [(&str, u8); 17] = [
        ("jan", 1),
        ("fev", 2),
        ("feb", 2),
        ("mar", 3),
        ("avr", 4),
        ("apr", 4),
        ("mai", 5),
        ("may", 5),
        ("juin", 6),
        ("jun", 6),
        ("jul", 7),
        ("juil", 7),
        ("aou", 8),
        ("aug", 8),
        ("sep", 9),
        ("oct", 10),
        ("nov", 11),
    ];
    if word.starts_with("dec") {
        return Some(12);
    }
    PREFIXES
        .iter()
        .find(|(prefix, _)| word.starts_with(prefix))
        .map(|(_, month)| *month)
}

fn collect<T>(
    connection: &Connection,
    sql: &str,
    read: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    Ok(connection
        .prepare(sql)?
        .query_map([], read)?
        .collect::<rusqlite::Result<_>>()?)
}

fn group<K: Eq + std::hash::Hash, V>(rows: Vec<(K, V)>) -> HashMap<K, Vec<V>> {
    let mut groups: HashMap<K, Vec<V>> = HashMap::new();
    for (key, value) in rows {
        groups.entry(key).or_default().push(value);
    }
    groups
}

impl Chronicle {
    pub fn load(connection: &Connection) -> Result<Self> {
        if !sqlite_object_exists(connection, "chronicle_evidence")? {
            return Ok(Self::default());
        }
        let places = collect(
            connection,
            "SELECT p.id, p.name, COALESCE(k.label, 'Lieu'), p.parent_place_id,
                    d.address, d.history, p.notes
             FROM places p LEFT JOIN place_details d ON d.place_id = p.id
             LEFT JOIN place_kinds k ON k.code = d.kind",
            |row| {
                Ok(Place {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    kind: row.get(2)?,
                    parent: row.get(3)?,
                    address: row.get(4)?,
                    history: row.get(5)?,
                    notes: row.get(6)?,
                })
            },
        )?;
        let stories = collect(
            connection,
            "SELECT s.id, s.title, k.label, s.date, s.narrative, s.parent_story_id
             FROM stories s JOIN story_kinds k ON k.code = s.kind",
            |row| {
                Ok(Story {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    kind: row.get(2)?,
                    date: row.get(3)?,
                    narrative: row.get(4)?,
                    parent: row.get(5)?,
                })
            },
        )?;
        let mut images = collect(
            connection,
            "SELECT l.place_id, m.filename, l.caption FROM media_places l
             JOIN media m ON m.id = l.media_id ORDER BY l.position, l.media_id",
            |row| Ok((Subject::Place(row.get(0)?), illustration(row)?)),
        )?;
        images.extend(collect(
            connection,
            "SELECT l.story_id, m.filename, l.caption FROM media_stories l
             JOIN media m ON m.id = l.media_id ORDER BY l.position, l.media_id",
            |row| Ok((Subject::Story(row.get(0)?), illustration(row)?)),
        )?);
        Ok(Self {
            available: true,
            places: places.into_iter().map(|place| (place.id, place)).collect(),
            stories: stories.into_iter().map(|story| (story.id, story)).collect(),
            participations: collect(
                connection,
                "SELECT id, story_id, person_id, role FROM story_people ORDER BY id",
                |row| {
                    Ok(Participation {
                        id: row.get(0)?,
                        story_id: row.get(1)?,
                        person_id: row.get(2)?,
                        role: row.get(3)?,
                    })
                },
            )?,
            steps: collect(
                connection,
                "SELECT story_id, place_id, role FROM story_places ORDER BY story_id, position, id",
                |row| {
                    Ok(Step {
                        story_id: row.get(0)?,
                        place_id: row.get(1)?,
                        role: row.get(2)?,
                    })
                },
            )?,
            stays: collect(
                connection,
                "SELECT s.id, s.person_id, s.place_id, r.label, s.date, s.notes
                 FROM person_places s JOIN place_roles r ON r.code = s.role ORDER BY s.id",
                |row| {
                    Ok(Stay {
                        id: row.get(0)?,
                        person_id: row.get(1)?,
                        place_id: row.get(2)?,
                        role: row.get(3)?,
                        date: row.get(4)?,
                        notes: row.get(5)?,
                    })
                },
            )?,
            place_events: group(collect(
                connection,
                "SELECT place_id, person_id, id FROM events WHERE place_id IS NOT NULL ORDER BY id",
                |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))),
            )?),
            story_events: group(collect(
                connection,
                "SELECT l.story_id, e.person_id, e.id FROM story_events l
                 JOIN events e ON e.id = l.event_id ORDER BY e.id",
                |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))),
            )?),
            proofs: group(load_proofs(connection)?),
            images: group(images),
        })
    }

    pub fn place(&self, id: i64) -> Option<&Place> {
        self.places.get(&id)
    }

    pub fn story(&self, id: i64) -> Option<&Story> {
        self.stories.get(&id)
    }

    /// By name.
    pub fn places(&self) -> Vec<&Place> {
        let mut places: Vec<&Place> = self.places.values().collect();
        places.sort_by_cached_key(|place| normalize(&place.name));
        places
    }

    /// By date, undated ones last.
    pub fn stories(&self) -> Vec<&Story> {
        let mut stories: Vec<&Story> = self.stories.values().collect();
        stories.sort_by_key(|story| (date_key(story.date.as_deref()), story.id));
        stories
    }

    /// « Château de Messilhac, Raulhac, Cantal »: a place inside its parents.
    pub fn full_name(&self, id: i64) -> String {
        let mut names = Vec::new();
        let mut next = Some(id);
        // A loop in the hierarchy stops at the number of places.
        while let Some(place) = next.and_then(|id| self.places.get(&id)) {
            names.push(place.name.as_str());
            next = place.parent.filter(|_| names.len() <= self.places.len());
        }
        names.join(", ")
    }

    pub fn inner_places(&self, id: i64) -> impl Iterator<Item = &Place> {
        self.places
            .values()
            .filter(move |place| place.parent == Some(id))
    }

    pub fn chapters(&self, id: i64) -> Vec<&Story> {
        self.stories()
            .into_iter()
            .filter(|story| story.parent == Some(id))
            .collect()
    }

    pub fn people_of(&self, story: i64) -> impl Iterator<Item = &Participation> {
        self.participations
            .iter()
            .filter(move |part| part.story_id == story)
    }

    pub fn steps_of(&self, story: i64) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(move |step| step.story_id == story)
    }

    pub fn stories_at(&self, place: i64) -> Vec<&Story> {
        self.stories()
            .into_iter()
            .filter(|story| self.steps_of(story.id).any(|step| step.place_id == place))
            .collect()
    }

    pub fn stays_at(&self, place: i64) -> Vec<&Stay> {
        let mut stays: Vec<&Stay> = self
            .stays
            .iter()
            .filter(|stay| stay.place_id == place)
            .collect();
        stays.sort_by_key(|stay| date_key(stay.date.as_deref()));
        stays
    }

    pub fn events_at(&self, place: i64) -> &[(PersonId, i64)] {
        self.place_events.get(&place).map_or(&[], Vec::as_slice)
    }

    pub fn events_told(&self, story: i64) -> &[(PersonId, i64)] {
        self.story_events.get(&story).map_or(&[], Vec::as_slice)
    }

    pub fn stories_of(&self, person: PersonId) -> impl Iterator<Item = (&Participation, &Story)> {
        self.participations
            .iter()
            .filter(move |part| part.person_id == person)
            .filter_map(|part| Some((part, self.stories.get(&part.story_id)?)))
    }

    pub fn stays_of(&self, person: PersonId) -> impl Iterator<Item = (&Stay, &Place)> {
        self.stays
            .iter()
            .filter(move |stay| stay.person_id == person)
            .filter_map(|stay| Some((stay, self.places.get(&stay.place_id)?)))
    }

    pub fn proofs(&self, subject: Subject) -> &[Evidence] {
        self.proofs.get(&subject).map_or(&[], Vec::as_slice)
    }

    pub fn images(&self, subject: Subject) -> &[Illustration] {
        self.images.get(&subject).map_or(&[], Vec::as_slice)
    }
}

fn illustration(row: &Row) -> rusqlite::Result<Illustration> {
    Ok(Illustration {
        file: row.get(1)?,
        caption: row.get(2)?,
    })
}

fn load_proofs(connection: &Connection) -> Result<Vec<(Subject, Evidence)>> {
    collect(
        connection,
        "SELECT c.story_id, c.story_person_id, c.place_id, c.person_place_id,
                s.id, c.claim, c.certainty, COALESCE(s.label, 'Sans source'),
                COALESCE(r.locator_value, s.reference), c.stance, c.notes
         FROM chronicle_evidence c
         LEFT JOIN readings r ON r.id = c.reading_id
         LEFT JOIN sources s ON s.id = COALESCE(c.source_id, r.source_id)
         ORDER BY c.certainty, c.id",
        |row| {
            let subject = match (
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, Option<i64>>(3)?,
            ) {
                (Some(id), _, _, _) => Subject::Story(id),
                (_, Some(id), _, _) => Subject::Participation(id),
                (_, _, Some(id), _) => Subject::Place(id),
                (_, _, _, id) => Subject::Stay(id.unwrap_or_default()),
            };
            let stance: String = row.get(9)?;
            let claim: String = row.get(5)?;
            Ok((
                subject,
                Evidence {
                    source_id: row.get(4)?,
                    claim: match stance.as_str() {
                        "contradicts" => format!("Contredit : {claim}"),
                        "neutral" => format!("Sans trancher : {claim}"),
                        _ => claim,
                    },
                    certainty: row.get(6)?,
                    source_label: row.get(7)?,
                    source_reference: row.get(8)?,
                    notes: row.get(10)?,
                },
            ))
        },
    )
}

#[cfg(test)]
#[path = "chronicle_tests.rs"]
mod tests;
