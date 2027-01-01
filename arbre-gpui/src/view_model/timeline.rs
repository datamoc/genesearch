use std::collections::BTreeSet;

use super::fan::siblings;
use crate::model::{PersonId, Tree, extract_year, normalize};

/// One event in an immediate-family timeline.
///
/// `date` is always the unmodified source value. `sort_year` is only a sorting
/// aid and must not be presented as a replacement for a partial or approximate
/// source date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineEntry {
    pub person_id: PersonId,
    pub event_id: i64,
    pub kind: String,
    pub date: Option<String>,
    pub place: Option<String>,
    pub details: Option<String>,
    pub sort_year: Option<i32>,
}

/// Builds the event timeline of a person and their immediate family.
///
/// The family comprises the person, parents, children, spouses and inferred
/// siblings. Dated events come first, ordered by their extracted year and then
/// by raw date, normalized person name, person ID and event ID. Undated events
/// come last. No missing date is inferred from another event.
pub fn timeline(tree: &Tree, id: PersonId) -> Vec<TimelineEntry> {
    if tree.person(id).is_none() {
        return Vec::new();
    }

    let mut family = BTreeSet::from([id]);
    for relatives in [tree.parents(id), tree.children(id), tree.spouses(id)] {
        family.extend(relatives.into_iter().map(|relative| relative.person_id));
    }
    family.extend(siblings(tree, id));

    let mut entries = Vec::new();
    for person_id in family {
        for event in tree.events(person_id) {
            entries.push(TimelineEntry {
                person_id,
                event_id: event.id,
                kind: event.kind.clone(),
                sort_year: event.date.as_deref().and_then(extract_year),
                date: event.date.clone(),
                place: event.place.clone(),
                details: event.details.clone(),
            });
        }
    }

    entries.sort_by(|left, right| {
        left.sort_year
            .is_none()
            .cmp(&right.sort_year.is_none())
            .then(left.sort_year.cmp(&right.sort_year))
            .then_with(|| {
                normalize(left.date.as_deref().unwrap_or(""))
                    .cmp(&normalize(right.date.as_deref().unwrap_or("")))
            })
            .then_with(|| {
                person_sort_name(tree, left.person_id).cmp(&person_sort_name(tree, right.person_id))
            })
            .then(left.person_id.cmp(&right.person_id))
            .then(left.event_id.cmp(&right.event_id))
    });
    entries
}

/// Counts grouped by normalized name, place, profession and event type.

fn person_sort_name(tree: &Tree, id: PersonId) -> String {
    tree.person(id)
        .map(|person| normalize(&person.full_name))
        .unwrap_or_default()
}

