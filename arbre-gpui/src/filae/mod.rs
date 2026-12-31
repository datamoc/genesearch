//! Filae connector: reads one sheet, compares it with the local person, and
//! copies one event at a time, in either direction, when the person asks.

mod client;
pub mod matching;
pub mod sync;

use std::{collections::HashMap, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

pub use client::{Client, Failure};

use crate::{
    model::{Evidence, PersonId, Tree, exact_year, extract_year, normalize, normalize_key},
    privacy,
    services::{today_iso, validate_database},
};

pub const LINK_PREFIX: &str = "filae.personne.";
const SITE_NAME: &str = "Filae";
/// Née APRÈS cette année, une personne est écartée sauf mort prouvée de
/// niveau A (règle de Michel, mise à jour le 31/12/2026).
const PRIVATE_BIRTH_YEAR: i32 = 1900;

/// GEDCOM tag of the site and kind used in the database.
const KINDS: [(&str, &str); 6] = [
    ("BIRT", "naissance"),
    ("BAPM", "baptême"),
    ("MARR", "mariage"),
    ("DEAT", "décès"),
    ("BURI", "inhumation"),
    ("OCCU", "profession"),
];

fn kind_of(tag: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(known, _)| *known == tag)
        .map(|(_, kind)| *kind)
}

fn tag_of(kind: &str) -> Option<&'static str> {
    let kind = normalize_key(kind);
    KINDS
        .iter()
        .find(|(_, known)| normalize_key(known) == kind)
        .map(|(tag, _)| *tag)
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEvent {
    pub kind: &'static str,
    pub date: String,
    pub place: String,
    /// The event as received: a change sends back what it does not touch.
    raw: Value,
}

impl RemoteEvent {
    /// The numeric Filae event id (`id`) — the form `linkedEventId` expects
    /// on media upload (validated live on 2026-12-31: a guid is refused with
    /// HTTP 400, see scripts/filae-api.md §3.4).
    pub fn event_id(&self) -> Option<i64> {
        self.raw["id"].as_i64()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRelative {
    pub id: String,
    pub name: String,
    pub birth: Option<i32>,
    pub death: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub id: String,
    pub name: String,
    pub events: Vec<RemoteEvent>,
    pub relatives: Vec<RemoteRelative>,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().trim().to_string()
}

fn year(value: &Value, key: &str) -> Option<i32> {
    value[key]
        .as_i64()
        .and_then(|year| i32::try_from(year).ok())
        .filter(|year| *year > 0)
}

fn full_name(value: &Value) -> String {
    format!("{} {}", text(value, "firstname"), text(value, "lastname"))
        .trim()
        .to_string()
}

/// Reads one sheet: three requests, for one click.
pub fn read_sheet(client: &mut Client, id: &str) -> Result<Sheet, Failure> {
    let person = client.get(&format!("tree/person?filaeDocId={id}"))?;
    let events = client.get(&format!("tree/event/by-person?filaeDocId={id}"))?;
    let relatives = client.get(&format!("tree/relationship/by-person?filaeDocId={id}"))?;
    Ok(sheet(id, &person, &events, &relatives))
}

fn sheet(id: &str, person: &Value, events: &Value, relatives: &Value) -> Sheet {
    let own = |event: &Value| {
        // The list also holds the births and deaths of the relatives.
        event["relation"]
            .as_str()
            .is_some_and(|role| matches!(role.to_lowercase().as_str(), "sujet" | "subject"))
    };
    Sheet {
        id: id.to_string(),
        name: full_name(person),
        events: events
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| own(event))
            .filter_map(|event| {
                Some(RemoteEvent {
                    kind: kind_of(event["type"].as_str()?)?,
                    date: text(event, "dateText"),
                    place: text(&event["place"], "FullName"),
                    raw: event.clone(),
                })
            })
            .collect(),
        relatives: relatives
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|relative| {
                let other = relative["personguid"].as_str()?.to_lowercase();
                (other != id && is_uuid(&other)).then(|| RemoteRelative {
                    id: other,
                    name: full_name(relative),
                    birth: year(relative, "birthYear"),
                    death: year(relative, "deathYear"),
                })
            })
            .collect(),
    }
}

/// Changes or adds one event of the sheet.
pub fn write_event(client: &mut Client, change: &Change) -> Result<(), Failure> {
    client.post("tree/event/event", &change.body)
}

/// A change ready to be sent, with the words that describe it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub before: String,
    pub after: String,
    body: Value,
}

/// Prepares the copy of a local event to the site.
pub fn prepare_change(sheet: &Sheet, line: &Line) -> Result<Change> {
    let Some(local) = &line.local else {
        bail!("Cet événement n’est pas dans la base locale.");
    };
    ensure!(
        !local.date.is_empty() || !local.place.is_empty(),
        "L’événement local n’a ni date ni lieu."
    );
    let tag = tag_of(line.kind).context("Ce type d’événement ne se copie pas vers Filae.")?;
    let raw = line.remote.as_ref().map(|remote| &remote.raw);
    ensure!(
        raw.is_some() || tag != "MARR",
        "Ajoutez d’abord le conjoint et le mariage sur Filae : ils créent la famille."
    );
    let old_place = line.remote.as_ref().map(|remote| remote.place.as_str());
    // An empty local value never erases the one of the site.
    let date = line
        .remote
        .as_ref()
        .map(|remote| remote.date.as_str())
        .filter(|_| local.date.is_empty())
        .unwrap_or(&local.date);
    let place = old_place
        .filter(|_| local.place.is_empty())
        .unwrap_or(&local.place);
    let kept = |key: &str| raw.map(|raw| raw[key].clone()).unwrap_or(Value::Null);
    let list = |key: &str| match kept(key) {
        Value::Array(list) => Value::Array(list),
        _ => json!([]),
    };
    let mut body = json!({
        "FilaeDocId": sheet.id,
        "EventType": tag,
        "GedcomDate": date,
        "PlaceName": place,
        "Description": kept("description"),
        "Tags": list("tags"),
        "Participants": list("participants"),
    });
    if let Some(raw) = raw {
        body["EventGuid"] = raw["eventGuid"].clone();
        if raw["familyGuid"].is_string() {
            body["FamilyGuid"] = raw["familyGuid"].clone();
        }
        // The map reference belongs to the old place only.
        if old_place == Some(place) && raw["place"]["id"].as_i64().is_some_and(|id| id > 0) {
            body["GeonameId"] = raw["place"]["id"].clone();
        }
        ensure!(
            body["EventGuid"].is_string(),
            "Filae n’a pas donné la référence de cet événement."
        );
    }
    Ok(Change {
        before: line.remote.as_ref().map_or_else(
            || "rien".to_string(),
            |remote| words(&remote.date, &remote.place),
        ),
        after: words(date, place),
        body,
    })
}

pub fn words(date: &str, place: &str) -> String {
    match (date.is_empty(), place.is_empty()) {
        (true, true) => "sans date ni lieu".to_string(),
        (false, true) => date.to_string(),
        (true, false) => place.to_string(),
        (false, false) => format!("{date}, {place}"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEvent {
    pub id: i64,
    pub date: String,
    pub place: String,
}

/// The same event on both sides, or on one only.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: &'static str,
    pub local: Option<LocalEvent>,
    pub remote: Option<RemoteEvent>,
}

impl Line {
    pub fn agrees(&self) -> bool {
        match (&self.local, &self.remote) {
            (Some(local), Some(remote)) => {
                normalize_key(&local.date) == normalize_key(&remote.date)
                    && normalize_key(&local.place) == normalize_key(&remote.place)
            }
            _ => false,
        }
    }
}

pub fn compare(tree: &Tree, person: PersonId, sheet: &Sheet) -> Vec<Line> {
    let mut lines = Vec::new();
    for (_, kind) in KINDS {
        let mut remotes = sheet
            .events
            .iter()
            .filter(|event| event.kind == kind)
            .cloned()
            .collect::<Vec<_>>();
        let locals = tree
            .events(person)
            .iter()
            .filter(|event| normalize_key(&event.kind) == normalize_key(kind))
            .map(|event| LocalEvent {
                id: event.id,
                date: event.date.clone().unwrap_or_default(),
                place: event.place.clone().unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        // Several marriages or trades: only the same year makes the same event.
        let single = remotes.len() <= 1 && locals.len() <= 1;
        for local in locals {
            let found = remotes.iter().position(|remote| {
                single
                    || match (extract_year(&local.date), extract_year(&remote.date)) {
                        (Some(left), Some(right)) => left == right,
                        (None, None) => {
                            normalize_key(&local.date) == normalize_key(&remote.date)
                                && normalize_key(&local.place) == normalize_key(&remote.place)
                        }
                        _ => false,
                    }
            });
            lines.push(Line {
                kind,
                local: Some(local),
                remote: found.map(|index| remotes.remove(index)),
            });
        }
        lines.extend(remotes.into_iter().map(|remote| Line {
            kind,
            local: None,
            remote: Some(remote),
        }));
    }
    lines
}

// Wired into the Filae view with the batch job (phase 4).
#[allow(dead_code)]
/// One linked person in a batch comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchEntry {
    pub person: PersonId,
    pub name: String,
    pub remote_id: String,
    /// The agreements and differences of the sheet; empty when unread.
    pub lines: Vec<Line>,
    /// Why the sheet could not be read or compared, when it could not.
    pub error: Option<String>,
}

#[allow(dead_code)]
/// The report of a batch comparison over the linked persons.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatchReport {
    pub entries: Vec<BatchEntry>,
    /// Persons the privacy gate keeps home.
    pub skipped: usize,
    /// Persons skipped by the 7-day freshness window (règle du 31/12/2026,
    /// renseigné par sync_tree).
    pub recents: usize,
}

#[allow(dead_code)]
impl BatchReport {
    /// Persons whose sheet was read.
    pub fn read(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.error.is_none())
            .count()
    }

    /// Persons whose sheet could not be read or compared.
    pub fn failed(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.error.is_some())
            .count()
    }

    /// Persons whose sheet disagrees with the base on at least one event.
    pub fn differing(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.error.is_none() && entry.lines.iter().any(|line| !line.agrees()))
            .count()
    }
}

/// Progression d'un lot de synchronisation, rapportée pendant l'exécution :
/// la vue l'affiche en direct et la persiste pour survivre à un redémarrage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncProgress {
    /// Numéro (1-based) de la personne en cours, sur le total des reliées.
    pub person_index: usize,
    pub persons_total: usize,
    /// Documents transférés depuis le début du lot (0 pendant une comparaison).
    pub documents_done: usize,
    /// Libellé de l'élément en cours (personne ou document).
    pub current: String,
}

impl SyncProgress {
    /// Le texte affiché pendant le lot.
    pub fn display(&self) -> String {
        if self.persons_total == 0 {
            // Énumération de l'arbre : seul le libellé compte (page lue).
            return self.current.clone();
        }
        if self.documents_done > 0 {
            format!(
                "{} · {} document(s) · personne {}/{}",
                self.current, self.documents_done, self.person_index, self.persons_total
            )
        } else {
            format!(
                "{} · personne {}/{}",
                self.current, self.person_index, self.persons_total
            )
        }
    }
}

/// Compares every linked person with their sheet, one request per person.
/// `read` fetches one sheet: the site client in the app, a fake in tests.
/// `progress` is called at the start of each person (1-based index, name).
/// Persons the privacy gate refuses are skipped, a person missing from the
/// base or a sheet that cannot be read is reported, and neither stops the lot.
#[allow(dead_code)]
pub fn compare_linked(
    tree: &Tree,
    links: &HashMap<PersonId, String>,
    mut read: impl FnMut(&str) -> Result<Sheet, Failure>,
    progress: &mut dyn FnMut(&SyncProgress),
) -> BatchReport {
    let mut report = BatchReport::default();
    let mut linked: Vec<(PersonId, String)> = links
        .iter()
        .map(|(person, remote)| (*person, remote.clone()))
        .collect();
    linked.sort_by_key(|(person, _)| *person);
    let total = linked.len();
    for (index, (person, remote_id)) in linked.into_iter().enumerate() {
        let local = tree.person(person);
        let name = local
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| remote_id.clone());
        progress(&SyncProgress {
            person_index: index + 1,
            persons_total: total,
            documents_done: 0,
            current: name.clone(),
        });
        if local.is_none() {
            report.entries.push(BatchEntry {
                person,
                name: String::new(),
                remote_id,
                lines: Vec::new(),
                error: Some("Personne absente de la base.".to_string()),
            });
            continue;
        }
        if !may_be_sent(tree, person) {
            report.skipped += 1;
            continue;
        }
        match read(&remote_id) {
            Ok(sheet) => {
                let lines = compare(tree, person, &sheet);
                report.entries.push(BatchEntry {
                    person,
                    name,
                    remote_id,
                    lines,
                    error: None,
                });
            }
            Err(failure) => {
                report.entries.push(BatchEntry {
                    person,
                    name,
                    remote_id,
                    lines: Vec::new(),
                    error: Some(failure.to_string()),
                });
            }
        }
    }
    report
}

/// Porte vie privée (règle de Michel, mise à jour le 31/12/2026) : une
/// personne née APRÈS 1900 est écartée, sauf si un décès est enregistré
/// dans la base avec une preuve de niveau A (acte lu) — un mort prouvé
/// peut être lu, téléchargé, envoyé ou relié. Née en 1900 ou avant (ou
/// sans date de naissance) : écartée si peut-être vivante (fenêtre de
/// 111 ans) ou si une note privée le demande. Sans aucune date : écartée.
pub fn may_be_sent(tree: &Tree, person: PersonId) -> bool {
    let birth_year = tree
        .life_dates(person)
        .0
        .as_deref()
        .and_then(extract_year);
    if birth_year.is_some_and(|year| year > PRIVATE_BIRTH_YEAR) {
        // Née après 1900 : il faut un décès prouvé de niveau A (acte lu).
        return has_proven_death(tree, person);
    }
    !life_status(tree, person).maybe_living
}

fn life_status(tree: &Tree, person: PersonId) -> privacy::LifeStatus {
    privacy::life_status(
        tree.person(person)
            .and_then(|person| person.notes.as_deref()),
        tree.events(person)
            .iter()
            .map(|event| (event.kind.as_str(), event.date.as_deref())),
        privacy::birth_cutoff(),
    )
}

/// Personne que la base dit récente ou privée. Contrairement à
/// `!may_be_sent`, une fiche encore sans date n'en fait pas partie.
pub fn is_protected(tree: &Tree, person: PersonId) -> bool {
    let status = life_status(tree, person);
    let dated = status.birth_year.is_some() || tree.life_dates(person).0.is_some();
    (dated || status.marked_private) && !may_be_sent(tree, person)
}

/// Un décès enregistré avec une preuve de niveau A (acte lu).
fn has_proven_death(tree: &Tree, person: PersonId) -> bool {
    tree.events(person).iter().any(|event| {
        is_death_event(&event.kind)
            && tree
                .event_evidence(event.id)
                .iter()
                .any(Evidence::is_record)
    })
}

/// Les kinds qui disent la mort, comme `privacy::life_status` (normalisés).
fn is_death_event(kind: &str) -> bool {
    matches!(
        normalize(kind).as_str(),
        "deces" | "death" | "deat" | "inhumation" | "burial" | "succession"
    )
}

pub fn is_filae(address: &str) -> bool {
    address
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host == "filae.com" || host.ends_with(".filae.com"))
}

/// Identifier of the person designated by an address of the site.
pub fn sheet_id(address: &str) -> Option<String> {
    let address = address.trim();
    if !is_filae(address) {
        return None;
    }
    address
        .split_once('?')?
        .1
        .split(['&', '#'])
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| key.eq_ignore_ascii_case("filaeDocId"))
        .map(|(_, value)| value.to_lowercase())
        .filter(|value| is_uuid(value))
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, letter)| match index {
            8 | 13 | 18 | 23 => letter == '-',
            _ => letter.is_ascii_hexdigit(),
        })
}

pub fn sheet_url(id: &str) -> String {
    format!("https://www.filae.com/individualsheet?filaeDocId={id}")
}

/// The one relative of `person` in the tree who can be this one of the site.
pub fn matching_relative(
    tree: &Tree,
    person: PersonId,
    remote: &RemoteRelative,
) -> Option<PersonId> {
    let name_words = |text: &str| {
        let mut words = normalize_key(text)
            .split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        words.sort();
        words
    };
    let wanted = name_words(&remote.name);
    let agrees = |shown: Option<i32>, known: Option<String>| match (
        shown,
        known.as_deref().and_then(exact_year),
    ) {
        (Some(shown), Some(known)) => shown == known,
        _ => true,
    };
    let mut found = [
        tree.parents(person),
        tree.spouses(person),
        tree.children(person),
    ]
    .into_iter()
    .flatten()
    .map(|relative| relative.person_id)
    .filter(|id| {
        tree.person(*id)
            .is_some_and(|other| name_words(&other.full_name) == wanted)
    })
    .filter(|id| {
        let (birth, death) = tree.life_dates(*id);
        agrees(remote.birth, birth) && agrees(remote.death, death)
    })
    .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [only] => Some(only),
        _ => None,
    }
}

fn open_for_writing(path: &Path) -> Result<Connection> {
    validate_database(path)?;
    let connection = Connection::open(path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", path.display()))?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.execute_batch("PRAGMA foreign_keys = ON")?;
    Ok(connection)
}

/// Links kept in `parametres`: local person → identifier of the site.
pub fn load_links(path: &Path) -> Result<HashMap<PersonId, String>> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let table = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'parametres'",
            [],
            |_| Ok(()),
        )
        .optional()?;
    if table.is_none() {
        return Ok(HashMap::new());
    }
    let mut statement = connection
        .prepare("SELECT cle, valeur FROM parametres WHERE cle LIKE 'filae.personne.%'")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut links = HashMap::new();
    for row in rows {
        let (key, value) = row?;
        if let Some(id) = key.strip_prefix(LINK_PREFIX).and_then(|id| id.parse().ok()) {
            links.insert(id, value);
        }
    }
    Ok(links)
}

pub fn save_link(path: &Path, person: PersonId, id: &str) -> Result<()> {
    ensure!(is_uuid(id), "Ce n’est pas l’adresse d’une fiche Filae.");
    let mut connection = open_for_writing(path)?;
    let tx = connection.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)",
    )?;
    let key = format!("{LINK_PREFIX}{person}");
    let taken: Option<String> = tx
        .query_row(
            "SELECT cle FROM parametres
             WHERE valeur = ?1 AND cle LIKE 'filae.personne.%' AND cle <> ?2",
            params![id, key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(other) = taken {
        bail!(
            "Cette fiche Filae est déjà reliée au n° {}.",
            other.trim_start_matches(LINK_PREFIX)
        );
    }
    tx.execute(
        "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
         ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
        params![key, id],
    )?;
    tx.commit()?;
    Ok(())
}

/// Reliée en lot des propositions d'appariement validées : une seule
/// transaction. Chaque lien passe le contrôle d'unicité de `save_link`
/// (une fiche distante ne sert qu'une fois) ; un lien déjà en place sur
/// une autre fiche distante, ou une fiche distante déjà prise, est ignoré
/// et compté — jamais écrasé. Une ligne research_log résume le lot.
/// Retourne le nombre de liens écrits.
pub fn save_links(path: &Path, links: &[(PersonId, String)]) -> Result<usize> {
    let mut connection = open_for_writing(path)?;
    let tx = connection.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)",
    )?;
    let mut written = 0;
    let mut skipped = 0;
    for (person, id) in links {
        if !is_uuid(id) {
            skipped += 1;
            continue;
        }
        let key = format!("{LINK_PREFIX}{person}");
        let existing: Option<String> = tx
            .query_row(
                "SELECT valeur FROM parametres WHERE cle = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            // Déjà reliée (à cette fiche ou à une autre) : on n'écrase
            // jamais le choix de l'utilisateur, on ignore.
            skipped += 1;
            continue;
        }
        let taken: Option<String> = tx
            .query_row(
                "SELECT cle FROM parametres
                 WHERE valeur = ?1 AND cle LIKE 'filae.personne.%' AND cle <> ?2",
                params![id, key],
                |row| row.get(0),
            )
            .optional()?;
        if taken.is_some() {
            skipped += 1;
            continue;
        }
        tx.execute(
            "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
             ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
            params![key, id],
        )?;
        written += 1;
    }
    log(
        &tx,
        "appariement en masse",
        &format!("{written} fiches reliées, {skipped} ignorées (déjà en place ou fiche distante déjà prise)"),
    )?;
    tx.commit()?;
    Ok(written)
}

/// Retire le lien Filae d'une personne (correction d'un appariement
/// erroné) et le journalise.
pub fn delete_link(path: &Path, person: PersonId) -> Result<()> {
    let mut connection = open_for_writing(path)?;
    let tx = connection.transaction()?;
    tx.execute(
        "DELETE FROM parametres WHERE cle = ?1",
        params![format!("{LINK_PREFIX}{person}")],
    )?;
    log(&tx, &format!("n° {person}"), "lien Filae retiré")?;
    tx.commit()?;
    Ok(())
}

fn log(tx: &Transaction, query: &str, result: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, ?2, ?3, '', ?4, '')",
        params![today_iso(), SITE_NAME, query, result],
    )?;
    Ok(())
}

/// Journal of a change made on the site.
pub fn log_change(path: &Path, person: PersonId, kind: &str, change: &Change) -> Result<()> {
    let mut connection = open_for_writing(path)?;
    let tx = connection.transaction()?;
    log(
        &tx,
        &format!("n° {person}, {kind}"),
        &format!("base → Filae : {} devient {}", change.before, change.after),
    )?;
    tx.commit()?;
    Ok(())
}

/// Copies an event of the site into the database, at level B: a tree is no
/// record. The previous value goes to the journal.
pub fn copy_to_database(path: &Path, person: PersonId, sheet: &Sheet, line: &Line) -> Result<()> {
    let remote = line
        .remote
        .as_ref()
        .context("Cet événement n’est pas sur Filae.")?;
    let mut connection = open_for_writing(path)?;
    let tx = connection.transaction()?;
    let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let (event, before) = match &line.local {
        Some(local) => {
            let changed = tx.execute(
                "UPDATE events SET date = COALESCE(?1, date), place = COALESCE(?2, place)
                 WHERE id = ?3 AND person_id = ?4
                   AND COALESCE(date, '') = ?5 AND COALESCE(place, '') = ?6",
                params![
                    filled(&remote.date),
                    filled(&remote.place),
                    local.id,
                    person,
                    local.date,
                    local.place
                ],
            )?;
            ensure!(
                changed == 1,
                "La base a changé entre-temps : rechargez-la avant de copier."
            );
            (local.id, words(&local.date, &local.place))
        }
        None => {
            tx.execute(
                "INSERT INTO events (person_id, kind, date, place) VALUES (?1, ?2, ?3, ?4)",
                params![
                    person,
                    line.kind,
                    filled(&remote.date),
                    filled(&remote.place)
                ],
            )?;
            (tx.last_insert_rowid(), "rien".to_string())
        }
    };
    let after = words(&remote.date, &remote.place);
    tx.execute(
        "INSERT INTO sources (label, url, consulted) VALUES (?1, ?2, ?3)",
        params![
            format!("Filae, arbre en ligne, fiche de {}", sheet.name),
            sheet_url(&sheet.id),
            today_iso()
        ],
    )?;
    let source = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO evidence (claim, event_id, source_id, certainty, reader, notes)
         VALUES (?1, ?2, ?3, 'B', 'utilisateur', 'Copié de l’arbre en ligne ; acte non lu.')",
        params![format!("{} : {after}", line.kind), event, source],
    )?;
    log(
        &tx,
        &format!("n° {person}, {}", line.kind),
        &format!("Filae → base : {before} devient {after}"),
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    const ID: &str = "7e0e582f-38cc-4c15-a1c1-31e671ca5d90";
    const OTHER: &str = "d66fdca7-c615-425f-88ab-248fef4c4522";

    fn sample(label: &str) -> (PathBuf, PathBuf) {
        let folder =
            std::env::temp_dir().join(format!("arbre-gpui-filae-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let database = folder.join("arbre.db");
        crate::services::create_database(&database, None).unwrap();
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "INSERT INTO persons (id, full_name) VALUES (1, 'Anne EXEMPLE'), (2, 'Jean EXEMPLE'), (3, 'Luc RECENT');
                 INSERT INTO relations (person_a, person_b, kind) VALUES (2, 1, 'parent');
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                   (10, 1, 'naissance', '25 NOV 1731', 'Bourg, France'),
                   (11, 1, 'mariage', '3 MAY 1757', NULL),
                   (12, 1, 'mariage', '1770', NULL),
                   (13, 2, 'naissance', '1700', NULL),
                   (14, 3, 'naissance', '1950', NULL);",
            )
            .unwrap();
        (folder, database)
    }

    fn remote_sheet() -> Sheet {
        let event = |kind: &str, date: &str, place: &str, role: &str| {
            json!({"type": kind, "dateText": date, "relation": role, "eventGuid": OTHER,
                   "description": "note", "tags": [], "participants": [{"id": ID}],
                   "place": {"id": 7, "FullName": place}})
        };
        sheet(
            ID,
            &json!({"firstname": "Anne", "lastname": "EXEMPLE"}),
            &json!([
                event("BIRT", "1731", "Bourg, France", "Sujet"),
                event("BIRT", "1758", "", "Enfant"),
                event("MARR", "3 MAY 1757", "Ville, France", "Sujet"),
                event("DEAT", "15 OCT 1814", "Bourg, France", "Sujet"),
            ]),
            &json!([
                {"personguid": ID, "firstname": "Anne", "lastname": "EXEMPLE"},
                {"personguid": OTHER, "firstname": "Jean", "lastname": "EXEMPLE", "birthYear": 1700, "deathYear": 0},
            ]),
        )
    }

    #[test]
    fn a_sheet_holds_the_own_events_and_the_relatives() {
        let sheet = remote_sheet();
        assert_eq!(sheet.events.len(), 3);
        assert_eq!(sheet.relatives.len(), 1);
        assert_eq!(sheet.relatives[0].death, None);
    }

    #[test]
    fn events_are_paired_by_kind_and_year() {
        let (folder, database) = sample("compare");
        let tree = Tree::load(&database).unwrap();
        let sheet = remote_sheet();
        let lines = compare(&tree, 1, &sheet);
        let sides = lines
            .iter()
            .map(|line| (line.kind, line.local.is_some(), line.remote.is_some()))
            .collect::<Vec<_>>();
        assert_eq!(
            sides,
            [
                ("naissance", true, true),
                ("mariage", true, true),
                ("mariage", true, false),
                ("décès", false, true)
            ]
        );
        assert!(!lines[0].agrees());
        assert_eq!(matching_relative(&tree, 1, &sheet.relatives[0]), Some(2));
        assert!(may_be_sent(&tree, 1) && !may_be_sent(&tree, 3));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_change_keeps_what_it_does_not_touch() {
        let (folder, database) = sample("change");
        let tree = Tree::load(&database).unwrap();
        let sheet = remote_sheet();
        let lines = compare(&tree, 1, &sheet);
        let birth = prepare_change(&sheet, &lines[0]).unwrap();
        assert_eq!(birth.body["GedcomDate"], "25 NOV 1731");
        assert_eq!(birth.body["EventGuid"], OTHER);
        assert_eq!(birth.body["GeonameId"], 7);
        assert_eq!(birth.body["Description"], "note");
        assert_eq!(birth.body["Participants"], json!([{"id": ID}]));
        // The local marriage has no place: the one of the site stays.
        let marriage = prepare_change(&sheet, &lines[1]).unwrap();
        assert_eq!(marriage.body["PlaceName"], "Ville, France");
        assert!(prepare_change(&sheet, &lines[2]).is_err());
        assert!(prepare_change(&sheet, &lines[3]).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_copy_to_the_database_is_proved_at_level_b_and_logged() {
        let (folder, database) = sample("copy");
        let tree = Tree::load(&database).unwrap();
        let sheet = remote_sheet();
        let lines = compare(&tree, 1, &sheet);
        copy_to_database(&database, 1, &sheet, &lines[1]).unwrap();
        copy_to_database(&database, 1, &sheet, &lines[3]).unwrap();
        // The event is no longer the one that was compared.
        assert!(copy_to_database(&database, 1, &sheet, &lines[1]).is_err());
        let tree = Tree::load(&database).unwrap();
        let marriage = tree.events(1).iter().find(|event| event.id == 11).unwrap();
        assert_eq!(marriage.place.as_deref(), Some("Ville, France"));
        assert_eq!(tree.event_evidence(11)[0].certainty, "B");
        assert_eq!(tree.life_dates(1).1.as_deref(), Some("15 OCT 1814"));
        let logged: i64 = Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM research_log WHERE base = 'Filae'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 2);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_sheet_belongs_to_one_person() {
        let (folder, database) = sample("links");
        save_link(&database, 1, ID).unwrap();
        save_link(&database, 1, ID).unwrap();
        assert!(save_link(&database, 2, ID).is_err());
        assert!(save_link(&database, 2, "abc").is_err());
        assert_eq!(
            load_links(&database).unwrap(),
            HashMap::from([(1, ID.to_string())])
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_batch_of_links_skips_conflicts_without_overwriting() {
        let (folder, database) = sample("batch-links");
        // n° 1 déjà relié à ID : un lot qui le relirait à OTHER l'ignore.
        save_link(&database, 1, ID).unwrap();
        let written = save_links(
            &database,
            &[
                (1, OTHER.to_string()), // déjà relié ailleurs : ignoré
                (2, OTHER.to_string()), // écrit
                (3, OTHER.to_string()), // fiche distante déjà prise : ignoré
                (9, "abc".to_string()), // pas un guid : ignoré
            ],
        )
        .unwrap();
        assert_eq!(written, 1);
        assert_eq!(
            load_links(&database).unwrap(),
            HashMap::from([(1, ID.to_string()), (2, OTHER.to_string())])
        );
        // Un second passage du même lot n'écrit plus rien.
        assert_eq!(
            save_links(&database, &[(2, OTHER.to_string())]).unwrap(),
            0
        );
        // Retirer un lien se fait proprement et se journalise.
        delete_link(&database, 2).unwrap();
        assert_eq!(
            load_links(&database).unwrap(),
            HashMap::from([(1, ID.to_string())])
        );
        let logged: i64 = Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM research_log WHERE base = 'Filae'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 3); // le lot, son second passage, le retrait
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_addresses_of_the_site_are_accepted() {
        assert_eq!(sheet_id(&sheet_url(ID)).as_deref(), Some(ID));
        assert_eq!(
            sheet_id(&format!("https://filae.com.exemple.org/?filaeDocId={ID}")),
            None
        );
        assert_eq!(sheet_id("https://www.filae.com/tree/map?gedcomId=1"), None);
    }

    #[test]
    fn a_batch_compares_the_linked_persons_and_skips_the_private_ones() {
        let (folder, database) = sample("batch");
        let tree = Tree::load(&database).unwrap();
        // Person 1 is linked and readable, person 2's sheet fails, person 3
        // (born 1950) is kept home by the privacy gate, person 9 is unknown.
        let links = HashMap::from([
            (1, ID.to_string()),
            (2, OTHER.to_string()),
            (3, ID.to_string()),
            (9, ID.to_string()),
        ]);
        let mut asked = Vec::new();
        let report = compare_linked(
            &tree,
            &links,
            |id| {
                asked.push(id.to_string());
                if id == OTHER {
                    Err(Failure::SignedOut)
                } else {
                    Ok(remote_sheet())
                }
            },
            &mut |_| {},
        );
        // The private person and the unknown one are never asked for.
        assert_eq!(asked, vec![ID.to_string(), OTHER.to_string()]);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.read(), 1);
        assert_eq!(report.failed(), 2);
        assert_eq!(report.differing(), 1);
        assert_eq!(report.entries.len(), 3);
        // Entries come out in person order, whatever the map's order.
        assert_eq!(
            report
                .entries
                .iter()
                .map(|entry| entry.person)
                .collect::<Vec<_>>(),
            vec![1, 2, 9]
        );
        assert_eq!(report.entries[0].name, "Anne EXEMPLE");
        assert!(report.entries[0].error.is_none());
        assert!(!report.entries[0].lines.is_empty());
        assert_eq!(
            report.entries[1].error.as_deref(),
            Some("La session Filae est terminée : reconnectez-vous.")
        );
        assert_eq!(
            report.entries[2].error.as_deref(),
            Some("Personne absente de la base.")
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_privacy_gate_allows_a_proven_death_after_1900() {
        // Règle de Michel du 31/12/2026 : née après 1900, il faut un décès
        // enregistré avec une preuve de niveau A (acte lu).
        let (folder, database) = sample("privacy");
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "INSERT INTO persons (id, full_name) VALUES
                   (4, 'Mort PROUVE'), (5, 'Mort NOTICE'), (6, 'Ne EN 1900'),
                   (7, 'Ne EN 1905'), (8, 'Sans DATE');
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                   (20, 4, 'naissance', '1950', NULL), (21, 4, 'décès', '2010', NULL),
                   (22, 5, 'naissance', '1950', NULL), (23, 5, 'décès', '2010', NULL),
                   (24, 6, 'naissance', '1900', NULL),
                   (25, 7, 'naissance', '1905', NULL);
                 INSERT INTO evidence (claim, event_id, certainty) VALUES
                   ('décès prouvé', 21, 'A'),
                   ('décès en notice', 23, 'B');",
            )
            .unwrap();
        let tree = Tree::load(&database).unwrap();
        assert!(may_be_sent(&tree, 4)); // née en 1950, décès preuve A : autorisée
        assert!(!may_be_sent(&tree, 5)); // preuve B seulement : écartée
        assert!(may_be_sent(&tree, 6)); // née en 1900 exactement : pas « après »
        assert!(!may_be_sent(&tree, 7)); // née en 1905 sans décès : écartée
        assert!(!may_be_sent(&tree, 8)); // sans aucune date : écartée
        assert!(!may_be_sent(&tree, 3)); // Luc RECENT (1950, sans décès)
        assert!(may_be_sent(&tree, 1)); // née en 1731
        fs::remove_dir_all(folder).unwrap();
    }
}
