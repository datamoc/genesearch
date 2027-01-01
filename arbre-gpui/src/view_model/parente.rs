use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::{PersonId, Relative, Tree};

/// The direction of one step in a shortest relationship path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathDirection {
    /// `to` is a parent of `from`.
    Parent,
    /// `to` is a child of `from`.
    Child,
    /// `to` is a spouse of `from`.
    Spouse,
}

/// One directed edge in a shortest path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathStep {
    pub from: PersonId,
    pub to: PersonId,
    pub direction: PathDirection,
    pub relation_id: i64,
}

/// Finds a shortest path using only parent, child and spouse links.
///
/// Breadth-first search guarantees a minimal number of edges. Neighbours are
/// visited in parent, child, spouse order and in [`Tree`]'s deterministic
/// relative order. Two unknown IDs return `None`; an existing person to
/// themselves returns an empty path.
pub fn shortest_path(tree: &Tree, start: PersonId, goal: PersonId) -> Option<Vec<PathStep>> {
    if tree.person(start).is_none() || tree.person(goal).is_none() {
        return None;
    }
    if start == goal {
        return Some(Vec::new());
    }

    let mut queue = VecDeque::from([start]);
    let mut visited = HashSet::from([start]);
    let mut previous: HashMap<PersonId, PathStep> = HashMap::new();

    while let Some(current) = queue.pop_front() {
        for (relative, direction) in path_neighbours(tree, current) {
            let next = relative.person_id;
            if !visited.insert(next) {
                continue;
            }
            previous.insert(
                next,
                PathStep {
                    from: current,
                    to: next,
                    direction,
                    relation_id: relative.relation_id,
                },
            );
            if next == goal {
                return Some(reconstruct_path(&previous, start, goal));
            }
            queue.push_back(next);
        }
    }
    None
}

/// The broad category of an inferred kinship label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KinshipKind {
    /// A common ancestor was found.
    Blood,
    /// No common ancestor was found, but a path uses a spouse link.
    Alliance,
    /// Neither a common ancestor nor an alliance path was found.
    Indirect,
}

/// The confidence level assigned to inferred kinship.
///
/// This module deliberately has no higher-confidence variant: every label is
/// an inference and must be presented as level C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KinshipLevel {
    C,
}

/// A human-readable kinship inference and its mandatory confidence level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kinship {
    pub label: String,
    pub kind: KinshipKind,
    pub level: KinshipLevel,
}

/// Infers the relationship of `other` to `person` from common ancestors.
///
/// Only parent links are used to find ancestors. The closest common ancestor
/// determines direct, sibling, avuncular and cousin labels; cousin degree and
/// removal are calculated from the two distances. Every result has level C.
/// If no common ancestor exists, the result falls back to alliance when a
/// shortest path uses a spouse link, or to indirect otherwise.
pub fn kinship(tree: &Tree, person: PersonId, other: PersonId) -> Kinship {
    if tree.person(person).is_none() || tree.person(other).is_none() {
        return inferred_kinship(KinshipKind::Indirect, "Parenté indirecte ou inconnue");
    }
    if person == other {
        return inferred_kinship(KinshipKind::Blood, "Même personne");
    }

    let person_ancestors = ancestor_distances(tree, person);
    let other_ancestors = ancestor_distances(tree, other);
    let common = person_ancestors
        .iter()
        .filter_map(|(ancestor, person_distance)| {
            other_ancestors
                .get(ancestor)
                .map(|other_distance| (*ancestor, *person_distance, *other_distance))
        })
        .min_by_key(|(ancestor, person_distance, other_distance)| {
            (
                (*person_distance).max(*other_distance),
                person_distance + other_distance,
                *ancestor,
            )
        });

    let Some((_ancestor, person_distance, other_distance)) = common else {
        let alliance = shortest_path(tree, person, other).is_some_and(|path| {
            path.iter()
                .any(|step| step.direction == PathDirection::Spouse)
        });
        return if alliance {
            inferred_kinship(KinshipKind::Alliance, "Parenté par alliance")
        } else {
            inferred_kinship(KinshipKind::Indirect, "Parenté indirecte ou inconnue")
        };
    };

    let label = match (person_distance, other_distance) {
        (0, 0) => "Même personne".to_string(),
        (1, 0) => "Parent".to_string(),
        (0, 1) => "Enfant".to_string(),
        (2, 0) => "Grand-parent".to_string(),
        (0, 2) => "Petit-enfant".to_string(),
        (distance, 0) if distance >= 3 => format!("Ancêtre direct (éloignement {distance})"),
        (0, distance) if distance >= 3 => {
            format!("Descendant direct (éloignement {distance})")
        }
        (1, 1) => "Frère/sœur".to_string(),
        (distance, 1) if distance >= 2 => avuncular_label("Oncle/tante", distance - 2),
        (1, distance) if distance >= 2 => avuncular_label("Neveu/nièce", distance - 2),
        (left, right) => {
            let degree = left.min(right) - 1;
            let removal = left.abs_diff(right);
            let ordinal = if degree == 1 {
                "1er".to_string()
            } else {
                format!("{degree}e")
            };
            if removal == 0 {
                format!("Cousinage au {ordinal} degré")
            } else {
                format!("Cousinage au {ordinal} degré, éloignement {removal}")
            }
        }
    };
    inferred_kinship(KinshipKind::Blood, &label)
}

fn path_neighbours(tree: &Tree, id: PersonId) -> Vec<(Relative, PathDirection)> {
    let mut result = Vec::new();
    result.extend(
        tree.parents(id)
            .into_iter()
            .map(|relative| (relative, PathDirection::Parent)),
    );
    result.extend(
        tree.children(id)
            .into_iter()
            .map(|relative| (relative, PathDirection::Child)),
    );
    result.extend(
        tree.spouses(id)
            .into_iter()
            .map(|relative| (relative, PathDirection::Spouse)),
    );
    result
}

fn reconstruct_path(
    previous: &HashMap<PersonId, PathStep>,
    start: PersonId,
    goal: PersonId,
) -> Vec<PathStep> {
    let mut path = Vec::new();
    let mut current = goal;
    while current != start {
        let Some(step) = previous.get(&current).cloned() else {
            return Vec::new();
        };
        current = step.from;
        path.push(step);
    }
    path.reverse();
    path
}

pub(crate) fn ancestor_distances(tree: &Tree, id: PersonId) -> HashMap<PersonId, usize> {
    let mut distances = HashMap::from([(id, 0)]);
    let mut queue = VecDeque::from([id]);
    while let Some(current) = queue.pop_front() {
        let next_distance = distances[&current] + 1;
        for parent in tree.parents(current) {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                distances.entry(parent.person_id)
            {
                entry.insert(next_distance);
                queue.push_back(parent.person_id);
            }
        }
    }
    distances
}

fn inferred_kinship(kind: KinshipKind, label: &str) -> Kinship {
    Kinship {
        label: label.to_string(),
        kind,
        level: KinshipLevel::C,
    }
}

fn avuncular_label(base: &str, removal: usize) -> String {
    if removal == 0 {
        base.to_string()
    } else {
        format!("{base} (éloignement {removal})")
    }
}

