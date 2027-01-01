//! Records read for the tree: one entry per source behind a level A proof,
//! with the images kept next to the database.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use crate::model::{
    Evidence, PersonId, Source, Tree, extract_year, is_birth_kind, is_death_kind, normalize,
};

/// Years accepted in a label: shelf marks also contain four-digit numbers.
const YEARS: std::ops::RangeInclusive<i32> = 1500..=1950;
pub(crate) const IMAGE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "tif"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Birth,
    Marriage,
    Death,
    Other,
}

impl RecordKind {
    pub const ALL: [Self; 4] = [Self::Birth, Self::Marriage, Self::Death, Self::Other];

    pub fn label(self) -> &'static str {
        match self {
            Self::Birth => "Naissances",
            Self::Marriage => "Mariages",
            Self::Death => "Décès",
            Self::Other => "Autres",
        }
    }

    /// The first word that names a type of record decides: « Baptême de X,
    /// fils du mariage Y » is a baptism.
    fn from_text(text: &str) -> Option<Self> {
        let text = normalize(text);
        [
            ("naissance", Self::Birth),
            ("bapte", Self::Birth),
            ("mariage", Self::Marriage),
            ("deces", Self::Death),
            ("sepulture", Self::Death),
            ("inhumation", Self::Death),
            ("obituaire", Self::Death),
        ]
        .into_iter()
        .filter_map(|(word, kind)| text.find(word).map(|position| (position, kind)))
        .min_by_key(|(position, _)| *position)
        .map(|(_, kind)| kind)
    }

    fn from_event(kind: &str) -> Self {
        if is_birth_kind(kind) {
            Self::Birth
        } else if is_death_kind(kind) {
            Self::Death
        } else {
            Self::from_text(kind).unwrap_or(Self::Other)
        }
    }
}

pub struct Claim {
    pub text: String,
    pub certainty: String,
}

pub struct Record {
    pub source_id: i64,
    pub label: String,
    pub reference: Option<String>,
    pub year: Option<i32>,
    pub kind: RecordKind,
    /// Existing local files, in reading order.
    pub images: Vec<PathBuf>,
    pub claims: Vec<Claim>,
    /// Distinct notes of the proofs: transcriptions, doubts, corrections.
    pub notes: Vec<String>,
    pub people: Vec<PersonId>,
}

/// Every record, oldest first; undated ones come last.
pub struct Records {
    pub list: Vec<Record>,
}

/// What the tree says about one source.
#[derive(Default)]
struct Usage<'a> {
    evidence: Vec<&'a Evidence>,
    events: Vec<(RecordKind, Option<&'a str>)>,
    people: Vec<PersonId>,
}

impl<'a> Usage<'a> {
    fn add(&mut self, evidence: &'a Evidence, people: &[PersonId]) {
        self.evidence.push(evidence);
        for id in people {
            if !self.people.contains(id) {
                self.people.push(*id);
            }
        }
    }
}

impl Records {
    /// `folder` holds the database, `travail/sources/` and `tmp/cache_web/`
    /// (before the 2026-12-25 migration: `sources/` and `cache_web/`).
    pub fn build(tree: &Tree, folder: &Path) -> Self {
        let mut usages: HashMap<i64, Usage> = HashMap::new();
        let mut links: BTreeMap<i64, BTreeSet<PersonId>> = BTreeMap::new();
        for person in tree.people() {
            for event in tree.events(person.id) {
                for evidence in tree.event_evidence(event.id) {
                    let Some(source) = evidence.source_id.filter(|_| !evidence.is_refuted()) else {
                        continue;
                    };
                    let usage = usages.entry(source).or_default();
                    usage.add(evidence, &[person.id]);
                    usage
                        .events
                        .push((RecordKind::from_event(&event.kind), event.date.as_deref()));
                }
            }
            for relative in tree
                .parents(person.id)
                .into_iter()
                .chain(tree.spouses(person.id))
            {
                links
                    .entry(relative.relation_id)
                    .or_default()
                    .extend([person.id, relative.person_id]);
            }
        }
        for (relation, people) in links {
            let people = people.into_iter().collect::<Vec<_>>();
            for evidence in tree.relation_evidence(relation) {
                if let Some(source) = evidence.source_id.filter(|_| !evidence.is_refuted()) {
                    usages.entry(source).or_default().add(evidence, &people);
                }
            }
        }

        let mut list = Vec::new();
        for source in tree.sources() {
            let Some(usage) = usages.remove(&source.id) else {
                continue;
            };
            if !usage.evidence.iter().any(|proof| proof.is_record()) {
                continue;
            }
            list.push(record(source, usage, folder));
        }
        list.sort_by(|left, right| {
            (left.year.is_none(), left.year, &left.label, left.source_id).cmp(&(
                right.year.is_none(),
                right.year,
                &right.label,
                right.source_id,
            ))
        });
        Self { list }
    }

    pub fn get(&self, source_id: i64) -> Option<&Record> {
        self.list
            .iter()
            .find(|record| record.source_id == source_id)
    }

    pub fn with_image(&self) -> usize {
        self.list
            .iter()
            .filter(|record| !record.images.is_empty())
            .count()
    }
}

fn record(source: &Source, usage: Usage, folder: &Path) -> Record {
    let kind = RecordKind::from_text(&source.label)
        .or_else(|| usage.events.first().map(|(kind, _)| *kind))
        .unwrap_or(RecordKind::Other);
    let event_year = || {
        usage
            .events
            .iter()
            .filter(|(event, _)| *event == kind)
            .find_map(|(_, date)| date.and_then(extract_year))
    };
    let year = record_year(&source.label)
        .or_else(event_year)
        .or_else(|| source.reference.as_deref().and_then(record_year));

    let mut claims: Vec<Claim> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for evidence in &usage.evidence {
        if !claims.iter().any(|claim| claim.text == evidence.claim) {
            claims.push(Claim {
                text: evidence.claim.clone(),
                certainty: evidence.certainty.clone(),
            });
        }
        if let Some(note) = &evidence.notes
            && !note.trim().is_empty()
            && !notes.contains(note)
        {
            notes.push(note.clone());
        }
    }
    Record {
        source_id: source.id,
        label: source.label.clone(),
        reference: source.reference.clone(),
        year,
        kind,
        images: images(source, folder),
        claims,
        notes,
        people: usage.people,
    }
}

/// Year of the record written in a label. The span of a register, such as
/// « 1792-1822 », is not a date.
fn record_year(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let is_year = |start: usize| {
        bytes
            .get(start..start + 4)
            .is_some_and(|run| run.iter().all(u8::is_ascii_digit))
            && !bytes.get(start + 4).is_some_and(u8::is_ascii_alphanumeric)
            && (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
    };
    let separator = |index: usize| matches!(bytes.get(index), Some(b'-' | b'/'));
    (0..bytes.len())
        .filter(|&start| is_year(start))
        .filter(|&start| {
            let opens = separator(start + 4) && is_year(start + 5);
            let closes = start >= 5 && separator(start - 1) && is_year(start - 5);
            !opens && !closes
        })
        .filter_map(|start| text[start..start + 4].parse().ok())
        .find(|year| YEARS.contains(year))
}

fn images(source: &Source, folder: &Path) -> Vec<PathBuf> {
    let kept = source
        .local_file
        .iter()
        .flat_map(|files| files.split(';'))
        .map(|file| folder.join(file.trim().replace('\\', "/")))
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    IMAGE_EXTENSIONS.contains(&extension.to_lowercase().as_str())
                })
                && path.is_file()
        })
        .collect::<Vec<_>>();
    if !kept.is_empty() {
        return kept;
    }
    let Some((register, pages)) = register_pages(source) else {
        return Vec::new();
    };
    // Since the 2026-12-25 migration the cache lives in tmp/cache_web; fall back
    // to the old cache_web/ location while a base still references it.
    let images = folder.join("tmp").join("cache_web").join("images");
    let register = if images.join(register).is_dir() {
        images.join(register)
    } else {
        folder.join("cache_web").join("images").join(register)
    };
    pages
        .into_iter()
        .filter_map(|page| cached_page(&register, page))
        .collect()
}

/// A page downloaded by `consulter.py`: `012.jpg` or `FRAD…_012.jpg`.
fn cached_page(register: &Path, page: u32) -> Option<PathBuf> {
    let path = register.join(format!("{page:03}.jpg"));
    if path.is_file() {
        return Some(path);
    }
    let suffix = format!("_{page:03}.jpg");
    std::fs::read_dir(register)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(&suffix))
        })
}

/// Register identifier and pages of a record, from its address and shelf mark.
fn register_pages(source: &Source) -> Option<(&str, Vec<u32>)> {
    let (_, ark) = source.url.as_deref()?.split_once("ark:/")?;
    let mut parts = ark.split('/').skip(1);
    let register =
        parts.next()?.split(['?', '#']).next().filter(|name| {
            !name.is_empty()
                && !name.contains("..")
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.')
        })?;
    let texts = [source.reference.as_deref(), Some(source.label.as_str())];
    let cited = |words: &[&str]| {
        texts
            .into_iter()
            .flatten()
            .find_map(|text| words.iter().find_map(|word| cited_pages(text, word)))
    };
    let Some(page) = parts.nth(2).and_then(|page| page.parse().ok()) else {
        return Some((register, cited(&["vues ", "vue ", "images ", "image "])?));
    };
    // The address gives the first page; the shelf mark tells if it runs over.
    let pages = cited(&["images "])
        .filter(|pages| pages.first() == Some(&page))
        .unwrap_or_else(|| vec![page]);
    Some((register, pages))
}

/// Pages after `word`: « images 21 (bas) et 22 (haut) sur 25 » gives 21 and 22,
/// « image 3/42 » gives 3. Only two consecutive pages count as one record.
fn cited_pages(text: &str, word: &str) -> Option<Vec<u32>> {
    let (_, rest) = text.split_once(word)?;
    let rest = rest.split(['/', ',']).next()?;
    let rest = rest.split(" sur ").next()?;
    let mut numbers = rest
        .split(|character: char| !character.is_ascii_digit())
        .filter_map(|number| number.parse::<u32>().ok());
    let first = numbers.next()?;
    let mut pages = vec![first];
    pages.extend(numbers.next().filter(|next| *next == first + 1));
    Some(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(url: &str, reference: &str) -> Source {
        Source {
            id: 1,
            label: "Mariage fictif".to_string(),
            reference: Some(reference.to_string()),
            url: Some(url.to_string()),
            local_file: None,
        }
    }

    #[test]
    fn year_ignores_register_spans_and_shelf_marks() {
        assert_eq!(
            record_year("Registre 1792-1822, mariage A x B, 3 mai 1811"),
            Some(1811)
        );
        assert_eq!(
            record_year("décès, V4E 5999, acte du 01/02/1863"),
            Some(1863)
        );
        assert_eq!(record_year("4E030424, BMS 1748/1756"), None);
        assert_eq!(record_year("baptême 1757-04-02"), Some(1757));
        assert_eq!(record_year("1 floréal an V"), None);
        assert_eq!(record_year("été"), None);
    }

    #[test]
    fn first_word_gives_the_kind() {
        assert_eq!(
            RecordKind::from_text("Baptême de X, né avant le mariage"),
            Some(RecordKind::Birth)
        );
        assert_eq!(
            RecordKind::from_text("Sépulture de Y"),
            Some(RecordKind::Death)
        );
        assert_eq!(RecordKind::from_text("Contrat"), None);
    }

    #[test]
    fn pages_come_from_the_address_and_the_shelf_mark() {
        let address = "https://exemple.fr/ark:/11971/vta1/daogrp/0/21";
        let pages = |url, reference| {
            register_pages(&source(url, reference)).map(|(name, pages)| (name.to_string(), pages))
        };
        let found = |pages: &[u32]| Some(("vta1".to_string(), pages.to_vec()));
        assert_eq!(
            pages(address, "images 21 (bas) et 22 (haut) sur 25"),
            found(&[21, 22])
        );
        assert_eq!(pages(address, "images 21/22"), found(&[21]));
        assert_eq!(pages(address, "images 3-4"), found(&[21]));
        assert_eq!(
            pages("https://exemple.fr/ark:/11971/vta1", "acte 8, vue 269/361"),
            found(&[269])
        );
        assert_eq!(pages("https://exemple.fr/ark:/11971/../0", "vue 1"), None);
        assert_eq!(pages("https://exemple.fr/", "vue 1"), None);
        assert_eq!(
            pages(
                "https://www.archives57.com/ark:/23948/1493624.1829630/dao/0/60",
                "9 NUM/742EC3, image 60/96"
            ),
            Some(("1493624.1829630".to_string(), vec![60]))
        );
    }

    #[test]
    fn records_concerning_recent_persons_are_listed_like_the_others() {
        let connection = crate::model::tests::fixture();
        connection
            .execute_batch(
                "INSERT INTO events (id, person_id, kind, date) VALUES (50, 2, 'naissance', '1870');
                 INSERT INTO sources (id, label) VALUES (32, 'Baptême fictif');
                 INSERT INTO evidence (id, claim, event_id, source_id, certainty) VALUES
                     (60, 'Naissance de Jean', 50, 32, 'A');",
            )
            .unwrap();
        let tree = Tree::from_connection(&connection).unwrap();
        let records = Records::build(&tree, Path::new("absent"));
        // Source 30 proves the birth of a person born in 1900: listed too.
        assert_eq!(records.list.len(), 2);
        let record = records
            .list
            .iter()
            .find(|record| record.source_id == 32)
            .unwrap();
        assert_eq!(record.year, Some(1870));
        assert_eq!(record.people, vec![2]);
        assert!(record.images.is_empty());
    }
}
