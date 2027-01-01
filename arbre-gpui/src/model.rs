use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::chronicle::Chronicle;

pub type PersonId = i64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub id: PersonId,
    pub gedcom_id: Option<String>,
    pub full_name: String,
    pub given_names: Option<String>,
    pub surname: Option<String>,
    pub sex: Option<String>,
    pub notes: Option<String>,
}

impl Person {
    /// Fathers and husbands first, mothers and wives last, unknown sex between.
    pub fn sex_rank(&self) -> u8 {
        match self.sex.as_deref().map(str::trim) {
            Some("M" | "m") => 0,
            Some("F" | "f") => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: i64,
    pub kind: String,
    pub date: Option<String>,
    pub place: Option<String>,
    pub details: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub source_id: Option<i64>,
    pub claim: String,
    pub certainty: String,
    pub source_label: String,
    pub source_reference: Option<String>,
    pub notes: Option<String>,
}

impl Evidence {
    /// Read on a record: level A.
    pub fn is_record(&self) -> bool {
        self.certainty.trim().eq_ignore_ascii_case("A")
    }

    /// Whether this proof is explicitly marked as refuted and must therefore
    /// be excluded from the current proof level. The row remains available in
    /// the local details as historical evidence.
    pub fn is_refuted(&self) -> bool {
        self.notes
            .as_deref()
            .is_some_and(|notes| normalize(notes).trim_start().starts_with("[refute"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: i64,
    pub label: String,
    pub reference: Option<String>,
    pub url: Option<String>,
    /// Images kept next to the database, separated by semicolons.
    pub local_file: Option<String>,
}

type EvidenceMap = HashMap<i64, Vec<Evidence>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relative {
    pub relation_id: i64,
    pub person_id: PersonId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnionDetails {
    pub relation_id: i64,
    pub union_type: String,
    pub date_text: Option<String>,
    pub date_min: Option<String>,
    pub date_max: Option<String>,
    pub place: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FtsHit {
    pub kind: String,
    pub id: i64,
    pub person_id: Option<PersonId>,
    pub title: String,
    pub places: String,
}

/// A read-only, in-memory snapshot of the genealogical database.
///
/// The SQLite connection is closed after loading. The UI therefore cannot
/// accidentally modify the user's tree while navigating.
pub struct Tree {
    people: BTreeMap<PersonId, Person>,
    sources: Vec<Source>,
    events: HashMap<PersonId, Vec<Event>>,
    event_evidence: EvidenceMap,
    relation_evidence: EvidenceMap,
    parents: HashMap<PersonId, Vec<Relative>>,
    children: HashMap<PersonId, Vec<Relative>>,
    spouses: HashMap<PersonId, Vec<Relative>>,
    parentage_types: HashMap<i64, String>,
    union_details: HashMap<i64, UnionDetails>,
    union_children: HashMap<i64, Vec<PersonId>>,
    chronicle: Chronicle,
    has_fts: bool,
    pub event_count: usize,
    pub relation_count: usize,
    default_racine: Option<PersonId>,
}

impl Tree {
    pub fn empty() -> Self {
        Self {
            people: BTreeMap::new(),
            sources: Vec::new(),
            events: HashMap::new(),
            event_evidence: HashMap::new(),
            relation_evidence: HashMap::new(),
            parents: HashMap::new(),
            children: HashMap::new(),
            spouses: HashMap::new(),
            parentage_types: HashMap::new(),
            union_details: HashMap::new(),
            union_children: HashMap::new(),
            chronicle: Chronicle::default(),
            has_fts: false,
            event_count: 0,
            relation_count: 0,
            default_racine: None,
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let connection = connect_read_only(path)
            .with_context(|| format!("Impossible d’ouvrir {} en lecture seule", path.display()))?;
        Self::from_connection(&connection)
            .with_context(|| format!("Impossible de lire la base {}", path.display()))
    }

    pub(crate) fn from_connection(connection: &Connection) -> Result<Self> {
        let mut people = BTreeMap::new();
        {
            let mut statement = connection.prepare(
                "SELECT id, gedcom_id, full_name, given_names, surname, sex, notes
                 FROM persons ORDER BY id",
            )?;
            let rows = statement.query_map([], |row| {
                let person = Person {
                    id: row.get(0)?,
                    gedcom_id: row.get(1)?,
                    full_name: row.get(2)?,
                    given_names: row.get(3)?,
                    surname: row.get(4)?,
                    sex: row.get(5)?,
                    notes: row.get(6)?,
                };
                Ok(person)
            })?;
            for row in rows {
                let person = row?;
                people.insert(person.id, person);
            }
        }

        let mut events: HashMap<PersonId, Vec<Event>> = HashMap::new();
        let mut event_count = 0;
        {
            let mut statement = connection.prepare(
                "SELECT id, person_id, kind, date, place, details
                 FROM events ORDER BY person_id, id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, PersonId>(1)?,
                    Event {
                        id: row.get(0)?,
                        kind: row.get(2)?,
                        date: row.get(3)?,
                        place: row.get(4)?,
                        details: row.get(5)?,
                    },
                ))
            })?;
            for row in rows {
                let (person_id, event) = row?;
                events.entry(person_id).or_default().push(event);
                event_count += 1;
            }
        }

        let (event_evidence, relation_evidence) = load_evidence(connection)?;
        let sources = load_sources(connection)?;
        let mut parents: HashMap<PersonId, Vec<Relative>> = HashMap::new();
        let mut children: HashMap<PersonId, Vec<Relative>> = HashMap::new();
        let mut spouses: HashMap<PersonId, Vec<Relative>> = HashMap::new();
        let mut relation_count = 0;
        {
            let mut statement = connection
                .prepare("SELECT id, person_a, person_b, kind FROM relations ORDER BY id")?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, PersonId>(1)?,
                    row.get::<_, PersonId>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (relation_id, person_a, person_b, kind) = row?;
                relation_count += 1;
                match normalize(&kind).as_str() {
                    "parent" => {
                        parents.entry(person_b).or_default().push(Relative {
                            relation_id,
                            person_id: person_a,
                        });
                        children.entry(person_a).or_default().push(Relative {
                            relation_id,
                            person_id: person_b,
                        });
                    }
                    "epoux" | "epouse" | "spouse" | "conjoint" | "conjointe" => {
                        spouses.entry(person_a).or_default().push(Relative {
                            relation_id,
                            person_id: person_b,
                        });
                        spouses.entry(person_b).or_default().push(Relative {
                            relation_id,
                            person_id: person_a,
                        });
                    }
                    _ => {
                        // Other relation types remain in SQLite but are not
                        // presented as parent/child/spouse links by this view.
                    }
                }
            }
        }

        for relations in [&mut parents, &mut children, &mut spouses] {
            for relatives in relations.values_mut() {
                relatives.retain(|relative| people.contains_key(&relative.person_id));
                relatives.sort_by_cached_key(|relative| {
                    (
                        normalize(&people[&relative.person_id].full_name),
                        relative.person_id,
                        relative.relation_id,
                    )
                });
            }
        }

        // The father always comes first, whatever the given names are.
        for relatives in parents.values_mut() {
            relatives.sort_by_key(|relative| people[&relative.person_id].sex_rank());
        }

        let parentage_types = load_parentage_types(connection)?;
        let union_details = load_union_details(connection)?;
        let union_children = load_union_children(connection)?;
        let chronicle = Chronicle::load(connection)?;
        let has_fts = sqlite_object_exists(connection, "recherche_fts")?;
        let default_racine = read_default_racine(connection, &people);

        let tree = Self {
            people,
            sources,
            events,
            event_evidence,
            relation_evidence,
            parents,
            children,
            spouses,
            parentage_types,
            union_details,
            union_children,
            chronicle,
            has_fts,
            event_count,
            relation_count,
            default_racine,
        };
        Ok(tree)
    }

    pub fn len(&self) -> usize {
        self.people.len()
    }

    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    pub fn default_racine(&self) -> Option<PersonId> {
        self.default_racine
    }

    /// Iterates over all people in ascending identifier order.
    pub fn people(&self) -> impl Iterator<Item = &Person> {
        self.people.values()
    }

    /// Places with a history and shared stories.
    pub fn chronicle(&self) -> &Chronicle {
        &self.chronicle
    }

    pub fn sources(&self) -> &[Source] {
        &self.sources
    }

    pub fn first_person_id(&self) -> Option<PersonId> {
        self.people.keys().next().copied()
    }

    pub fn person(&self, id: PersonId) -> Option<&Person> {
        self.people.get(&id)
    }

    pub fn events(&self, id: PersonId) -> &[Event] {
        self.events.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn event_evidence(&self, event_id: i64) -> &[Evidence] {
        self.event_evidence
            .get(&event_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn relation_evidence(&self, relation_id: i64) -> &[Evidence] {
        self.relation_evidence
            .get(&relation_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Optional v0.14.0 parentage link type (e.g. `biologique`, `adoptif`)
    /// for a parent/child `relations.id`.
    pub fn parentage_type(&self, relation_id: i64) -> Option<&str> {
        self.parentage_types.get(&relation_id).map(String::as_str)
    }

    /// Optional v0.14.0 union metadata for a couple `relations.id`.
    pub fn union_details(&self, relation_id: i64) -> Option<&UnionDetails> {
        self.union_details.get(&relation_id)
    }

    /// Whether the optional v0.14.0 `recherche_fts` FTS5 index is present.
    pub fn has_fts(&self) -> bool {
        self.has_fts
    }

    /// Optional v0.14.0 children linked to a couple `relations.id` via `union_enfants`.
    pub fn union_children(&self, relation_id: i64) -> &[PersonId] {
        self.union_children
            .get(&relation_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn parents(&self, id: PersonId) -> Vec<Relative> {
        self.parents.get(&id).cloned().unwrap_or_default()
    }

    pub fn children(&self, id: PersonId) -> Vec<Relative> {
        self.children.get(&id).cloned().unwrap_or_default()
    }

    pub fn spouses(&self, id: PersonId) -> Vec<Relative> {
        self.spouses.get(&id).cloned().unwrap_or_default()
    }

    /// Case- and accent-insensitive search. Every whitespace-separated term
    /// must occur in the person's names or identifiers. An exact numeric ID is
    /// ranked first without hiding other matches.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Person> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let exact_id = query.parse::<PersonId>().ok();
        let terms: Vec<String> = query
            .split_whitespace()
            .map(normalize)
            .filter(|term| !term.is_empty())
            .collect();
        let mut matches: Vec<&Person> = self
            .people
            .values()
            .filter(|person| {
                let haystack = normalize(&format!(
                    "{} {} {} {} {}",
                    person.full_name,
                    person.given_names.as_deref().unwrap_or(""),
                    person.surname.as_deref().unwrap_or(""),
                    person.gedcom_id.as_deref().unwrap_or(""),
                    person.id
                ));
                terms.iter().all(|term| haystack.contains(term))
            })
            .collect();
        matches.sort_by(|left, right| {
            let left_rank = if Some(left.id) == exact_id { 0 } else { 1 };
            let right_rank = if Some(right.id) == exact_id { 0 } else { 1 };
            left_rank
                .cmp(&right_rank)
                .then(normalize(&left.full_name).cmp(&normalize(&right.full_name)))
                .then(left.id.cmp(&right.id))
        });
        matches.truncate(limit);
        matches
    }

    /// Raw birth and death dates, without inferring one event from another or
    /// reducing a partial date to a year. Multiple dates remain separate.
    pub fn life_dates(&self, id: PersonId) -> (Option<String>, Option<String>) {
        let mut birth_dates = Vec::new();
        let mut death_dates = Vec::new();
        for event in self.events(id) {
            let Some(date) = event.date.as_deref() else {
                continue;
            };
            if is_birth_kind(&event.kind) {
                birth_dates.push(date);
            } else if is_death_kind(&event.kind) {
                death_dates.push(date);
            }
        }
        let join = |dates: Vec<&str>| {
            if dates.is_empty() {
                None
            } else {
                Some(dates.join(" | "))
            }
        };
        (join(birth_dates), join(death_dates))
    }
}

pub(crate) fn connect_read_only(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?)
}

fn read_default_racine(
    connection: &Connection,
    people: &BTreeMap<PersonId, Person>,
) -> Option<PersonId> {
    let raw: String = connection
        .query_row(
            "SELECT valeur FROM parametres WHERE cle = 'racine_person_id'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let id = raw.trim().parse::<PersonId>().ok()?;
    people.contains_key(&id).then_some(id)
}

/// Safe FTS5 query across persons, events and citations using the optional
/// `recherche_fts` index, resolving each match back to its `person_id` when
/// possible. Returns an empty list if the index is absent or if the query has
/// no searchable terms.
pub fn search_full_text(path: &Path, query: &str, limit: usize) -> Result<Vec<FtsHit>> {
    let fts_query = build_fts_query(query);
    if fts_query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let connection = connect_read_only(path)
        .with_context(|| format!("Impossible d’ouvrir {} en lecture seule", path.display()))?;
    if !sqlite_object_exists(&connection, "recherche_fts")? {
        return Ok(Vec::new());
    }
    let sql = if sqlite_object_exists(&connection, "reading_targets")? {
        "SELECT f.cible_type, f.cible_id, f.titre, f.lieux,
                COALESCE(
                    CASE WHEN f.cible_type = 'personne' THEN f.cible_id END,
                    e.person_id,
                    rt.person_id,
                    ert.person_id,
                    rel.person_a,
                    urel.person_a
                ) AS person_id
         FROM recherche_fts f
         LEFT JOIN events e ON f.cible_type = 'evenement' AND e.id = f.cible_id
         LEFT JOIN reading_targets rt ON f.cible_type = 'citation' AND rt.reading_id = f.cible_id
         LEFT JOIN events ert ON rt.event_id = ert.id
         LEFT JOIN relations rel ON rt.relation_id = rel.id
         LEFT JOIN relations urel ON rt.union_relation_id = urel.id
         WHERE recherche_fts MATCH ?1
         LIMIT ?2"
    } else {
        "SELECT f.cible_type, f.cible_id, f.titre, f.lieux,
                COALESCE(
                    CASE WHEN f.cible_type = 'personne' THEN f.cible_id END,
                    e.person_id
                ) AS person_id
         FROM recherche_fts f
         LEFT JOIN events e ON f.cible_type = 'evenement' AND e.id = f.cible_id
         WHERE recherche_fts MATCH ?1
         LIMIT ?2"
    };
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(rusqlite::params![fts_query, limit as i64], |row| {
        Ok(FtsHit {
            kind: row.get(0)?,
            id: row.get(1)?,
            title: row.get(2)?,
            places: row.get(3)?,
            person_id: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn build_fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|term| format!("\"{}\"*", term.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn sqlite_object_exists(connection: &Connection, name: &str) -> Result<bool> {
    let exists: Option<i64> = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1 LIMIT 1",
            [name],
            |row| row.get(0),
        )
        .ok();
    Ok(exists.is_some())
}

fn load_parentage_types(connection: &Connection) -> Result<HashMap<i64, String>> {
    let mut map = HashMap::new();
    if !sqlite_object_exists(connection, "parentage_details")? {
        return Ok(map);
    }
    let mut statement = connection.prepare(
        "SELECT relation_id, lien_type FROM parentage_details WHERE lien_type IS NOT NULL",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (relation_id, lien_type) = row?;
        let trimmed = lien_type.trim();
        if !trimmed.is_empty() {
            map.insert(relation_id, trimmed.to_string());
        }
    }
    Ok(map)
}

fn load_union_details(connection: &Connection) -> Result<HashMap<i64, UnionDetails>> {
    let mut map = HashMap::new();
    if !sqlite_object_exists(connection, "union_details")? {
        return Ok(map);
    }
    let mut statement = connection.prepare(
        "SELECT relation_id, type_union, date_texte, date_min, date_max, lieu, notes
         FROM union_details",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(UnionDetails {
            relation_id: row.get(0)?,
            union_type: row.get(1)?,
            date_text: row.get(2)?,
            date_min: row.get(3)?,
            date_max: row.get(4)?,
            place: row.get(5)?,
            notes: row.get(6)?,
        })
    })?;
    for row in rows {
        let details = row?;
        map.insert(details.relation_id, details);
    }
    Ok(map)
}

fn load_union_children(connection: &Connection) -> Result<HashMap<i64, Vec<PersonId>>> {
    let mut map: HashMap<i64, Vec<PersonId>> = HashMap::new();
    if !sqlite_object_exists(connection, "union_enfants")? {
        return Ok(map);
    }
    let mut statement = connection
        .prepare("SELECT union_id, enfant_id FROM union_enfants ORDER BY union_id, enfant_id")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, PersonId>(1)?))
    })?;
    for row in rows {
        let (union_id, child_id) = row?;
        map.entry(union_id).or_default().push(child_id);
    }
    Ok(map)
}

fn load_sources(connection: &Connection) -> Result<Vec<Source>> {
    let mut statement =
        connection.prepare("SELECT id, label, reference, url, local_file FROM sources")?;
    let rows = statement.query_map([], |row| {
        Ok(Source {
            id: row.get(0)?,
            label: row.get(1)?,
            reference: row.get(2)?,
            url: row.get(3)?,
            local_file: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn load_evidence(connection: &Connection) -> Result<(EvidenceMap, EvidenceMap)> {
    let mut event_evidence: EvidenceMap = HashMap::new();
    let mut relation_evidence: EvidenceMap = HashMap::new();
    let mut statement = connection.prepare(
        "SELECT e.event_id, e.relation_id, e.claim, e.certainty, e.notes,
                s.label, s.reference, e.source_id
         FROM evidence e
         LEFT JOIN sources s ON s.id = e.source_id
         ORDER BY e.id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, Option<i64>>(0)?,
            row.get::<_, Option<i64>>(1)?,
            Evidence {
                source_id: row.get(7)?,
                claim: row.get(2)?,
                certainty: row.get(3)?,
                notes: row.get(4)?,
                source_label: row
                    .get::<_, Option<String>>(5)?
                    .unwrap_or_else(|| "Source non renseignée".to_string()),
                source_reference: row.get(6)?,
            },
        ))
    })?;
    for row in rows {
        let (event_id, relation_id, evidence) = row?;
        if let Some(event_id) = event_id {
            event_evidence
                .entry(event_id)
                .or_default()
                .push(evidence.clone());
        }
        if let Some(relation_id) = relation_id {
            relation_evidence
                .entry(relation_id)
                .or_default()
                .push(evidence);
        }
    }
    Ok((event_evidence, relation_evidence))
}

pub(crate) fn is_birth_kind(kind: &str) -> bool {
    matches!(normalize(kind).as_str(), "naissance" | "birth" | "birt")
}

pub(crate) fn is_death_kind(kind: &str) -> bool {
    matches!(normalize(kind).as_str(), "deces" | "death" | "deat")
}

/// Extracts a year for chronological sorting without altering the raw date.
/// Approximate dates are never rewritten into exact facts.
pub fn extract_year(date: &str) -> Option<i32> {
    let bytes = date.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index - start == 4
            && let Ok(year) = date[start..index].parse::<i32>()
        {
            return Some(year);
        }
    }

    let trimmed = date.trim();
    if !trimmed.is_empty()
        && trimmed.len() <= 4
        && trimmed.bytes().all(|byte| byte.is_ascii_digit())
    {
        trimmed.parse::<i32>().ok()
    } else {
        None
    }
}

/// First of the dates joined by [`Tree::life_dates`].
pub fn first_date(dates: &str) -> &str {
    dates.split(" | ").next().unwrap_or_default().trim()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateQualifier {
    About,
    Before,
    After,
}

/// How a date is approximate; none for an exact one.
pub fn date_qualifier(date: &str) -> Option<DateQualifier> {
    let word = date
        .trim()
        .split(|c: char| c.is_whitespace() || c == '.')
        .next()?
        .to_lowercase();
    match word.as_str() {
        "abt" | "est" | "cal" | "bet" | "from" | "to" | "vers" | "v" | "env" | "environ" | "ca"
        | "circa" | "entre" => Some(DateQualifier::About),
        "bef" | "avant" | "av" => Some(DateQualifier::Before),
        "aft" | "après" | "apres" | "ap" => Some(DateQualifier::After),
        _ => None,
    }
}

/// Year of a date that is not approximate.
pub fn exact_year(date: &str) -> Option<i32> {
    match date_qualifier(date) {
        None => extract_year(date),
        Some(_) => None,
    }
}

/// Search key: no accent, no case, single spaces.
pub fn normalize_key(text: &str) -> String {
    normalize(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn normalize(text: &str) -> String {
    text.nfkd()
        .filter(|character| !is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    pub(crate) fn fixture() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "
                CREATE TABLE persons (
                    id INTEGER PRIMARY KEY,
                    gedcom_id TEXT,
                    full_name TEXT NOT NULL,
                    given_names TEXT,
                    surname TEXT,
                    sex TEXT,
                    notes TEXT
                );
                CREATE TABLE events (
                    id INTEGER PRIMARY KEY,
                    person_id INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    date TEXT,
                    place TEXT,
                    details TEXT
                );
                CREATE TABLE relations (
                    id INTEGER PRIMARY KEY,
                    person_a INTEGER NOT NULL,
                    person_b INTEGER NOT NULL,
                    kind TEXT NOT NULL
                );
                CREATE TABLE sources (
                    id INTEGER PRIMARY KEY,
                    label TEXT NOT NULL,
                    reference TEXT,
                    url TEXT,
                    local_file TEXT
                );
                CREATE TABLE evidence (
                    id INTEGER PRIMARY KEY,
                    claim TEXT NOT NULL,
                    event_id INTEGER,
                    relation_id INTEGER,
                    source_id INTEGER,
                    certainty TEXT NOT NULL,
                    notes TEXT
                );
                INSERT INTO persons (id, gedcom_id, full_name, given_names, surname, sex) VALUES
                    (1, '@I1@', 'Élise Durand', 'Élise', 'Durand', 'F'),
                    (2, '@I2@', 'Jean Durand', 'Jean', 'Durand', 'M'),
                    (3, '@I3@', 'Anne Martin', 'Anne', 'Martin', 'F'),
                    (4, '@I4@', 'Marc Durand', 'Marc', 'Durand', 'M'),
                    (5, '@I5@', 'Louis Durand', 'Louis', 'Durand', 'M'),
                    (6, '@I6@', 'Anna 1', 'Anna', 'Autre', 'F');
                INSERT INTO events VALUES
                    (10, 1, 'naissance', '1900-05-06', 'Lyon', NULL),
                    (11, 1, 'décès', 'vers 1980', 'Paris', NULL),
                    (12, 1, 'baptême', '1899', 'Lyon', NULL),
                    (13, 1, 'inhumation', '1981', 'Paris', NULL);
                INSERT INTO relations VALUES
                    (20, 2, 1, 'parent'),
                    (21, 3, 1, 'parent'),
                    (22, 1, 4, 'époux'),
                    (23, 1, 5, 'parent');
                INSERT INTO sources (id, label, reference) VALUES
                    (30, 'Acte de naissance', 'cote 42'),
                    (31, 'Arbre familial', NULL);
                INSERT INTO evidence (id, claim, event_id, relation_id, source_id, certainty) VALUES
                    (40, 'Naissance d’Élise', 10, NULL, 30, 'A'),
                    (41, 'Parenté Jean-Élise', NULL, 20, 31, 'B');
                ",
            )
            .unwrap();
        connection
    }

    #[test]
    fn relation_directions_match_the_schema() {
        let tree = Tree::from_connection(&fixture()).unwrap();
        assert_eq!(
            tree.parents(1)
                .iter()
                .map(|relative| relative.person_id)
                .collect::<Vec<_>>(),
            vec![2, 3] // father first, although « Anne » sorts before « Jean »
        );
        assert_eq!(tree.children(2)[0].person_id, 1);
        assert_eq!(tree.children(1)[0].person_id, 5);
        assert_eq!(tree.spouses(1)[0].person_id, 4);
        assert_eq!(tree.spouses(4)[0].person_id, 1);
    }

    #[test]
    fn search_ignores_case_and_accents() {
        let tree = Tree::from_connection(&fixture()).unwrap();
        assert_eq!(tree.search("elise", 10)[0].id, 1);
        assert_eq!(tree.search("ÉLISE DURAND", 10)[0].id, 1);
        let numeric_matches = tree.search("1", 10);
        assert_eq!(numeric_matches[0].id, 1);
        assert_eq!(numeric_matches.len(), 2);
        assert_eq!(tree.search("durand", 10).len(), 4);
        assert!(tree.search("inconnu", 10).is_empty());
        assert!(tree.search("", 10).is_empty());
    }

    #[test]
    fn events_keep_their_source_and_certainty() {
        let tree = Tree::from_connection(&fixture()).unwrap();
        assert_eq!(
            tree.life_dates(1),
            (
                Some("1900-05-06".to_string()),
                Some("vers 1980".to_string())
            )
        );
        let evidence = tree.event_evidence(10);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].claim, "Naissance d’Élise");
        assert_eq!(evidence[0].certainty, "A");
        assert_eq!(evidence[0].source_label, "Acte de naissance");
        assert_eq!(evidence[0].source_reference.as_deref(), Some("cote 42"));
        assert_eq!(tree.relation_evidence(20)[0].certainty, "B");
        assert_eq!(tree.event_count, 4);
        assert_eq!(tree.relation_count, 4);
    }

    #[test]
    fn event_kind_aliases_keep_life_dates_and_refuted_notes() {
        let connection = fixture();
        connection
            .execute_batch(
                "
                INSERT INTO events (id, person_id, kind, date) VALUES
                    (20, 2, 'birth', '1876'),
                    (21, 2, 'DEAT', '1950');
                INSERT INTO evidence (id, claim, relation_id, source_id, certainty, notes) VALUES
                    (42, 'Variante réfutée', 20, 31, 'A', '  [RÉFUTÉ PAR A n°40]'),
                    (43, 'Écart conservé', 20, 31, 'C', '[ECART] à examiner'),
                    (44, 'Minuscules', 20, 31, 'A', '\t[réfuté par A]'),
                    (45, 'Sans accent', 20, 31, 'A', '[REFUTE PAR A]');
                ",
            )
            .unwrap();
        let tree = Tree::from_connection(&connection).unwrap();

        assert_eq!(
            tree.life_dates(2),
            (Some("1876".to_string()), Some("1950".to_string()))
        );
        let relation_proofs = tree.relation_evidence(20);
        assert_eq!(
            relation_proofs
                .iter()
                .filter(|proof| proof.is_refuted())
                .count(),
            3
        );
        assert!(
            relation_proofs
                .iter()
                .find(|proof| proof.claim == "Écart conservé")
                .is_some_and(|proof| !proof.is_refuted())
        );
    }

    #[test]
    fn sqlite_connection_is_read_only() {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "arbre-gpui-read-only-{}-{unique}.db",
            std::process::id()
        ));
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute("CREATE TABLE persons (id INTEGER PRIMARY KEY)", [])
                .unwrap();
        }
        let connection = connect_read_only(&path).unwrap();
        let result = connection.execute("INSERT INTO persons VALUES (1)", []);
        assert!(result.is_err());
        drop(connection);
        std::fs::remove_file(path).unwrap();
    }
}
