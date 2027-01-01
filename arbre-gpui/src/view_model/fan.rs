use std::collections::{BTreeSet, HashSet, VecDeque};

use super::branches::{BranchLink, BranchNode};
use crate::model::{PersonId, Relative, Tree, normalize};

/// Places of the ancestor fan. In a route, 0 is the father and 1 the mother.
pub struct AncestorFan {
    /// Known people. A common ancestor has one node for each of their places.
    pub nodes: Vec<BranchNode>,
    /// Places of a person already met closer to the root, or before on the same ring.
    pub repeated: HashSet<Vec<usize>>,
    /// Unknown parents of the people shown.
    pub missing: Vec<Vec<usize>>,
}

/// Father and mother of a person, each on their own side.
fn parent_sides(tree: &Tree, child: PersonId) -> [Option<Relative>; 2] {
    // Sorted by `Tree`: father, unknown sex, mother.
    match tree.parents(child).as_slice() {
        [] => [None, None],
        [only] => {
            let mother = tree
                .person(only.person_id)
                .is_some_and(|person| person.sex_rank() == 2);
            if mother {
                [None, Some(*only)]
            } else {
                [Some(*only), None]
            }
        }
        [first, .., last] => [Some(*first), Some(*last)],
    }
}

/// Unlike [`branch`], keeps an unknown parent's place and shows a common
/// ancestor at every place. Nobody is drawn as their own ancestor.
pub fn ancestor_fan(
    tree: &Tree,
    root: PersonId,
    max_generation: usize,
    max_places: usize,
) -> AncestorFan {
    let mut fan = AncestorFan {
        nodes: Vec::new(),
        repeated: HashSet::new(),
        missing: Vec::new(),
    };
    if max_places == 0 || tree.person(root).is_none() {
        return fan;
    }
    let root_node = BranchNode {
        person_id: root,
        generation: 0,
        route: Vec::new(),
        parent_route: None,
        link: None,
    };
    fan.nodes.push(root_node.clone());
    let mut seen = HashSet::from([root]);
    // Each place with the people on the line from the root.
    let mut queue = VecDeque::from([(root_node, vec![root])]);
    while let Some((node, line)) = queue.pop_front() {
        if node.generation >= max_generation {
            continue;
        }
        for (side, parent) in parent_sides(tree, node.person_id).into_iter().enumerate() {
            if fan.nodes.len() + fan.missing.len() >= max_places {
                return fan;
            }
            let mut route = node.route.clone();
            route.push(side);
            let Some(relative) = parent.filter(|parent| !line.contains(&parent.person_id)) else {
                fan.missing.push(route);
                continue;
            };
            if !seen.insert(relative.person_id) {
                fan.repeated.insert(route.clone());
            }
            let ancestor = BranchNode {
                person_id: relative.person_id,
                generation: node.generation + 1,
                route,
                parent_route: Some(node.route.clone()),
                link: Some(BranchLink {
                    relation_id: relative.relation_id,
                    parent_id: relative.person_id,
                    child_id: node.person_id,
                }),
            };
            let mut line = line.clone();
            line.push(relative.person_id);
            fan.nodes.push(ancestor.clone());
            queue.push_back((ancestor, line));
        }
    }
    fan
}

/// Returns brothers and sisters inferred from at least one common parent.
///
/// Full and half siblings are included, while the person herself is excluded.
/// No direct SQLite sibling relation is required or consulted, and no relation
/// identifier is fabricated. Results are ordered by normalized name then ID.
pub fn siblings(tree: &Tree, id: PersonId) -> Vec<PersonId> {
    let parents: HashSet<PersonId> = tree
        .parents(id)
        .into_iter()
        .map(|relative| relative.person_id)
        .collect();
    let mut candidates = BTreeSet::new();
    for parent in parents {
        candidates.extend(
            tree.children(parent)
                .into_iter()
                .map(|relative| relative.person_id),
        );
    }
    candidates.remove(&id);

    let mut result: Vec<PersonId> = candidates.into_iter().collect();
    result.sort_by(|left, right| {
        let left_name = tree
            .person(*left)
            .map(|person| normalize(&person.full_name))
            .unwrap_or_default();
        let right_name = tree
            .person(*right)
            .map(|person| normalize(&person.full_name))
            .unwrap_or_default();
        left_name.cmp(&right_name).then(left.cmp(right))
    });
    result
}

