use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::{PersonId, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchDirection {
    /// Follow parent links, from the root towards its ancestors.
    Ancestors,
    /// Follow child links, from the root towards its descendants.
    Descendants,
}

/// The parent-child relation used to reach a node in a branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BranchLink {
    pub relation_id: i64,
    pub parent_id: PersonId,
    pub child_id: PersonId,
}

/// One person in a breadth-first branch.
///
/// Routes contain indexes in the ordered relative lists returned by [`Tree`].
/// The root has generation 0, an empty route and no incoming link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchNode {
    pub person_id: PersonId,
    pub generation: usize,
    pub route: Vec<usize>,
    pub parent_route: Option<Vec<usize>>,
    pub link: Option<BranchLink>,
}

/// Builds an ancestor or descendant branch in breadth-first order.
///
/// The root counts as generation 0 and towards `max_nodes`. Each person is
/// emitted at most once, which also prevents cycles. A zero node limit or an
/// unknown root produces an empty branch. Routes use the deterministic order
/// of [`Tree::parents`] or [`Tree::children`].
pub fn branch(
    tree: &Tree,
    root: PersonId,
    direction: BranchDirection,
    max_generation: usize,
    max_nodes: usize,
) -> Vec<BranchNode> {
    if max_nodes == 0 || tree.person(root).is_none() {
        return Vec::new();
    }

    let root_node = BranchNode {
        person_id: root,
        generation: 0,
        route: Vec::new(),
        parent_route: None,
        link: None,
    };
    let mut nodes = vec![root_node.clone()];
    let mut queue = VecDeque::from([root_node]);
    let mut visited = HashSet::from([root]);

    while let Some(node) = queue.pop_front() {
        if node.generation >= max_generation || nodes.len() >= max_nodes {
            continue;
        }
        let relatives = match direction {
            BranchDirection::Ancestors => tree.parents(node.person_id),
            BranchDirection::Descendants => tree.children(node.person_id),
        };
        for (index, relative) in relatives.into_iter().enumerate() {
            if !visited.insert(relative.person_id) {
                continue;
            }
            let mut route = node.route.clone();
            route.push(index);
            let link = match direction {
                BranchDirection::Ancestors => BranchLink {
                    relation_id: relative.relation_id,
                    parent_id: relative.person_id,
                    child_id: node.person_id,
                },
                BranchDirection::Descendants => BranchLink {
                    relation_id: relative.relation_id,
                    parent_id: node.person_id,
                    child_id: relative.person_id,
                },
            };
            let child = BranchNode {
                person_id: relative.person_id,
                generation: node.generation + 1,
                route,
                parent_route: Some(node.route.clone()),
                link: Some(link),
            };
            nodes.push(child.clone());
            queue.push_back(child);
            if nodes.len() >= max_nodes {
                break;
            }
        }
    }

    nodes
}

/// Computes horizontal centers for a breadth-first branch using subtree widths.
///
/// Leaves receive `card_width`. An internal subtree reserves the sum of its
/// child subtree widths plus `sibling_gap`, and its person is centered between
/// the first and last child. The input must come from [`branch`], so reversing
/// it visits children before their parent. Routes are preserved as map keys.
pub fn subtree_layout(
    nodes: &[BranchNode],
    card_width: f32,
    sibling_gap: f32,
) -> HashMap<Vec<usize>, f32> {
    if nodes.is_empty() {
        return HashMap::new();
    }
    let card_width = card_width.max(1.);
    let sibling_gap = sibling_gap.max(0.);
    let mut children: HashMap<Vec<usize>, Vec<Vec<usize>>> = HashMap::new();
    for node in nodes {
        if let Some(parent_route) = &node.parent_route {
            children
                .entry(parent_route.clone())
                .or_default()
                .push(node.route.clone());
        }
    }

    let mut widths = HashMap::new();
    for node in nodes.iter().rev() {
        let child_routes = children.get(&node.route).map(Vec::as_slice).unwrap_or(&[]);
        let children_width = subtree_children_width(child_routes, &widths, sibling_gap);
        let width = if child_routes.is_empty() {
            card_width
        } else {
            children_width.max(card_width)
        };
        widths.insert(node.route.clone(), width);
    }

    let mut positions = HashMap::new();
    place_subtree(
        &nodes[0].route,
        0.,
        card_width,
        sibling_gap,
        &children,
        &widths,
        &mut positions,
    );
    positions
}

fn subtree_children_width(
    child_routes: &[Vec<usize>],
    widths: &HashMap<Vec<usize>, f32>,
    sibling_gap: f32,
) -> f32 {
    if child_routes.is_empty() {
        return 0.;
    }
    child_routes
        .iter()
        .map(|route| widths.get(route).copied().unwrap_or(0.))
        .sum::<f32>()
        + sibling_gap * (child_routes.len() - 1) as f32
}

fn place_subtree(
    route: &[usize],
    left: f32,
    card_width: f32,
    sibling_gap: f32,
    children: &HashMap<Vec<usize>, Vec<Vec<usize>>>,
    widths: &HashMap<Vec<usize>, f32>,
    positions: &mut HashMap<Vec<usize>, f32>,
) {
    let width = widths.get(route).copied().unwrap_or(card_width);
    let child_routes = children.get(route).map(Vec::as_slice).unwrap_or(&[]);
    if child_routes.is_empty() {
        positions.insert(route.to_vec(), left + width / 2.);
        return;
    }

    let children_width = subtree_children_width(child_routes, widths, sibling_gap);
    let mut child_left = left + (width - children_width) / 2.;
    let mut first_center = None;
    let mut last_center = None;
    for child_route in child_routes {
        place_subtree(
            child_route,
            child_left,
            card_width,
            sibling_gap,
            children,
            widths,
            positions,
        );
        let center = positions.get(child_route).copied().unwrap_or(child_left);
        first_center.get_or_insert(center);
        last_center = Some(center);
        child_left += widths.get(child_route).copied().unwrap_or(card_width) + sibling_gap;
    }
    let center = match (first_center, last_center) {
        (Some(first), Some(last)) => (first + last) / 2.,
        _ => left + width / 2.,
    };
    positions.insert(route.to_vec(), center);
}

