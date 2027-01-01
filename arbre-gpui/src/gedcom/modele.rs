use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use anyhow::{Result, bail};

use super::parser::{GedNode, parse_records, read_gedcom_text};
use super::MASKED_NOTE_LABEL;
use crate::model::PersonId;
use crate::privacy::{NamePhrases, birth_cutoff, life_status};

// ---------------------------------------------------------------------------
// Database row structs for export
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct DbPerson {
    pub(crate) id: PersonId,
    pub(crate) gedcom_id: Option<String>,
    pub(crate) full_name: String,
    pub(crate) given_names: Option<String>,
    pub(crate) surname: Option<String>,
    pub(crate) birth_name: Option<String>,
    pub(crate) sex: Option<String>,
    pub(crate) notes: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct DbEvent {
    pub(crate) id: i64,
    pub(crate) person_id: PersonId,
    pub(crate) kind: String,
    pub(crate) date: Option<String>,
    pub(crate) place: Option<String>,
    pub(crate) details: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct DbRelation {
    pub(crate) id: i64,
    pub(crate) person_a: PersonId,
    pub(crate) person_b: PersonId,
    pub(crate) kind: String,
}

#[derive(Clone, Debug)]
pub(crate) struct DbEvidence {
    pub(crate) id: i64,
    pub(crate) claim: String,
    pub(crate) event_id: Option<i64>,
    pub(crate) relation_id: Option<i64>,
    pub(crate) source_id: Option<i64>,
    pub(crate) certainty: String,
    pub(crate) reader: Option<String>,
    pub(crate) notes: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct DbSource {
    pub(crate) id: i64,
    pub(crate) label: String,
    pub(crate) url: Option<String>,
    pub(crate) reference: Option<String>,
    pub(crate) local_file: Option<String>,
    pub(crate) consulted: Option<String>,
}

// ---------------------------------------------------------------------------
// Living-person mask & independent second-pass leak checker
// ---------------------------------------------------------------------------

pub(crate) struct Mask {
    pub(crate) living: HashSet<PersonId>,
    pub(crate) phrases: NamePhrases,
}

impl Mask {
    pub(crate) fn new(
        persons: &BTreeMap<PersonId, DbPerson>,
        events_by_person: &HashMap<PersonId, Vec<DbEvent>>,
        active: bool,
    ) -> Self {
        if !active {
            return Self {
                living: HashSet::new(),
                phrases: NamePhrases::default(),
            };
        }
        let cutoff = birth_cutoff();
        let hidden = persons
            .values()
            .filter(|person| {
                let events = events_by_person.get(&person.id).into_iter().flatten();
                let events = events.map(|event| (event.kind.as_str(), event.date.as_deref()));
                life_status(person.notes.as_deref(), events, cutoff).maybe_living
            })
            .collect::<Vec<_>>();
        Self {
            living: hidden.iter().map(|person| person.id).collect(),
            phrases: NamePhrases::new(hidden.iter().map(|person| {
                (
                    person.full_name.as_str(),
                    person.given_names.as_deref(),
                    person.surname.as_deref(),
                )
            })),
        }
    }

    pub(crate) fn mentions_living(&self, text: &str) -> bool {
        self.phrases.found_in(text)
    }

    pub(crate) fn sanitize(&self, text: &str) -> String {
        if text.is_empty() {
            String::new()
        } else if self.mentions_living(text) {
            MASKED_NOTE_LABEL.to_string()
        } else {
            text.to_string()
        }
    }

    pub(crate) fn check_leaks(&self, path: &Path) -> Result<()> {
        if self.phrases.is_empty() {
            return Ok(());
        }
        let text = read_gedcom_text(path)?;
        let (records, _) = parse_records(&text);
        let mut leaks = BTreeSet::new();

        fn visit(
            mask: &Mask,
            node: &GedNode,
            trail: &mut Vec<String>,
            leaks: &mut BTreeSet<String>,
        ) {
            trail.push(node.tag.clone());
            let is_indi_name = trail.len() == 2 && trail[0] == "INDI" && trail[1] == "NAME";
            if !is_indi_name && mask.mentions_living(&node.value) {
                leaks.insert(trail.join("/"));
            }
            for child in &node.children {
                visit(mask, child, trail, leaks);
            }
            trail.pop();
        }

        let mut trail = Vec::new();
        for record in &records {
            visit(self, record, &mut trail, &mut leaks);
        }
        if !leaks.is_empty() {
            let where_list = leaks.into_iter().collect::<Vec<_>>().join(", ");
            bail!(
                "Export annulé : nom d’une personne probablement vivante détecté dans {where_list}"
            );
        }
        Ok(())
    }
}


