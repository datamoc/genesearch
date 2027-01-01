use std::collections::{HashMap, HashSet};

use super::parente::ancestor_distances;
use crate::model::{Evidence, PersonId, Tree};

/// Best evidence level attached to an entity. Declaration order is also the
/// severity order used when several proofs are attached to the same entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProofLevel {
    None,
    Unrecognized,
    C,
    B,
    A,
}

impl ProofLevel {
    pub fn from_certainty(certainty: &str) -> Self {
        match certainty.trim().to_ascii_uppercase().as_str() {
            "A" => Self::A,
            "B" => Self::B,
            "C" => Self::C,
            _ => Self::Unrecognized,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::Unrecognized => "?",
            Self::None => "—",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A · acte vu",
            Self::B => "B · notice secondaire",
            Self::C => "C · déduction",
            Self::Unrecognized => "? · niveau non reconnu",
            Self::None => "— · sans preuve courante",
        }
    }
}

/// Entity counts by their best current linked evidence level. The six
/// categories are mutually exclusive and sum to `total`. Private entities are
/// counted separately rather than being labeled as unproven.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EvidenceCounts {
    pub total: usize,
    pub a: usize,
    pub b: usize,
    pub c: usize,
    pub unrecognized: usize,
    pub unlinked: usize,
}

impl EvidenceCounts {
    fn record(&mut self, level: ProofLevel) {
        self.total += 1;
        match level {
            ProofLevel::A => self.a += 1,
            ProofLevel::B => self.b += 1,
            ProofLevel::C => self.c += 1,
            ProofLevel::Unrecognized => self.unrecognized += 1,
            ProofLevel::None => self.unlinked += 1,
        }
    }

    pub fn count(self, level: ProofLevel) -> usize {
        match level {
            ProofLevel::A => self.a,
            ProofLevel::B => self.b,
            ProofLevel::C => self.c,
            ProofLevel::Unrecognized => self.unrecognized,
            ProofLevel::None => self.unlinked,
        }
    }
}

/// Snapshot of evidence coverage. People and events describe their own facts;
/// relation levels are kept separately so a parent link never badges both
/// endpoints as if all their personal facts were proven.
pub struct ProofIndex {
    relation_levels: HashMap<i64, ProofLevel>,
    pub people: EvidenceCounts,
    pub events: EvidenceCounts,
    pub relations: EvidenceCounts,
}

impl ProofIndex {
    pub fn build(tree: &Tree) -> Self {
        let mut people = EvidenceCounts::default();
        let mut events = EvidenceCounts::default();
        for person in tree.people() {
            let mut person_level = ProofLevel::None;
            for event in tree.events(person.id) {
                let level = best_proof_level(tree.event_evidence(event.id));
                events.record(level);
                person_level = person_level.max(level);
            }
            people.record(person_level);
        }

        let mut relations = EvidenceCounts::default();
        let mut seen_relations = HashSet::new();
        let mut relation_levels = HashMap::new();
        for person in tree.people() {
            for relative in tree
                .parents(person.id)
                .into_iter()
                .chain(tree.spouses(person.id))
            {
                if !seen_relations.insert(relative.relation_id) {
                    continue;
                }
                let level = best_proof_level(tree.relation_evidence(relative.relation_id));
                relation_levels.insert(relative.relation_id, level);
                relations.record(level);
            }
        }

        Self {
            relation_levels,
            people,
            events,
            relations,
        }
    }

    pub fn relation_level(&self, relation_id: i64) -> ProofLevel {
        self.relation_levels
            .get(&relation_id)
            .copied()
            .unwrap_or(ProofLevel::None)
    }
}

pub(crate) fn best_proof_level(evidence: &[Evidence]) -> ProofLevel {
    evidence
        .iter()
        .filter(|proof| !proof.is_refuted())
        .map(|proof| ProofLevel::from_certainty(&proof.certainty))
        .max()
        .unwrap_or(ProofLevel::None)
}

/// Parent-child links among every ancestor of a person, however distant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AncestorCoverage {
    /// Links backed by a record that was read (level A).
    pub read: usize,
    /// All links, including `read`.
    pub public: usize,
}

/// Counts each parent-child pair once, even with pedigree collapse or cycles.
pub fn ancestor_coverage(tree: &Tree, proofs: &ProofIndex, root: PersonId) -> AncestorCoverage {
    let mut links: HashMap<(PersonId, PersonId), ProofLevel> = HashMap::new();
    for child in ancestor_distances(tree, root).into_keys() {
        for parent in tree.parents(child) {
            let level = proofs.relation_level(parent.relation_id);
            let best = links.entry((parent.person_id, child)).or_insert(level);
            *best = (*best).max(level);
        }
    }
    let mut coverage = AncestorCoverage::default();
    for level in links.values() {
        coverage.public += 1;
        coverage.read += usize::from(*level == ProofLevel::A);
    }
    coverage
}

/// Grandparent branch (0 to 3) of an ancestor, from its route in [`branch`].
/// Parents take the colour of their first grandparent branch; the root has none.
pub fn grandparent_branch(route: &[usize]) -> Option<usize> {
    let first = route.first()? % 2;
    let second = route.get(1).map_or(0, |index| index % 2);
    Some(first * 2 + second)
}

