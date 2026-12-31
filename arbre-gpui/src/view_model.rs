use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use crate::model::{
    Evidence, PersonId, Relative, Tree, exact_year, first_date, is_birth_kind, normalize,
};

pub use crate::model::extract_year;

/// The direction in which a branch is traversed.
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

fn best_proof_level(evidence: &[Evidence]) -> ProofLevel {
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
///
/// Normalized map keys ignore case, accents and surrounding whitespace. Names
/// use the recorded surname, falling back to the full name when no surname is
/// available. Professions come from the details of `profession`, `occupation`
/// or `métier` events. Empty values are ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Statistics {
    pub names: BTreeMap<String, usize>,
    pub places: BTreeMap<String, usize>,
    pub professions: BTreeMap<String, usize>,
    pub event_types: BTreeMap<String, usize>,
    pub death_ages: DeathAges,
    /// Broad trades, most frequent first.
    pub trade_families: Vec<(&'static str, usize)>,
    /// Detailed demographic, family, first-name and seasonality statistics.
    pub extended: ExtendedStats,
}

/// Generic summary for an integer sample; mean and median are hidden when `count < 5`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SummaryStats {
    pub count: usize,
    /// Arithmetic mean multiplied by 10 (rounded), formatted as `XX,Y` in the UI.
    pub mean_tenths: Option<i32>,
    pub median: Option<i32>,
    pub min: i32,
    pub max: i32,
}

impl SummaryStats {
    fn from_values(mut values: Vec<i32>) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        values.sort_unstable();
        let count = values.len();
        let (mean_tenths, median) = if count >= 5 {
            let sum: i64 = values.iter().map(|v| i64::from(*v)).sum();
            let mean = ((sum * 10) as f64 / count as f64).round() as i32;
            let med = (values[(count - 1) / 2] + values[count / 2]) / 2;
            (Some(mean), Some(med))
        } else {
            (None, None)
        };
        Self {
            count,
            mean_tenths,
            median,
            min: values[0],
            max: values[count - 1],
        }
    }
}

/// Ages at death computed from exact dates only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeathAges {
    pub count: usize,
    /// Hidden when fewer than 5 people qualify.
    pub mean_tenths: Option<i32>,
    /// Hidden when fewer than 5 people qualify.
    pub median: Option<i32>,
    pub min: i32,
    pub max: i32,
}

/// Classic genealogy demographics, rankings and seasonality computed offline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtendedStats {
    pub sex_male: usize,
    pub sex_female: usize,
    pub sex_unknown: usize,
    pub death_age_male: SummaryStats,
    pub death_age_female: SummaryStats,
    pub death_age_brackets: [(&'static str, usize); 5],
    /// Top 5 oldest people (exact birth & death years).
    pub oldest_people: Vec<(String, i32)>,
    pub children_per_mother: SummaryStats,
    pub children_per_father: SummaryStats,
    /// Top 5 parents with the most recorded children.
    pub largest_families: Vec<(String, usize)>,
    pub marriage_age_all: SummaryStats,
    pub marriage_age_male: SummaryStats,
    pub marriage_age_female: SummaryStats,
    /// Husband age minus wife age at marriage (exact birth years).
    pub spouse_age_gap: SummaryStats,
    /// Top 5 longest marriages (exact marriage date and both deaths).
    pub longest_marriages: Vec<(String, i32)>,
    pub first_child_age_mother: SummaryStats,
    pub first_child_age_father: SummaryStats,
    pub first_names_male: BTreeMap<String, usize>,
    pub first_names_female: BTreeMap<String, usize>,
    pub births_by_month: [usize; 12],
    pub marriages_by_month: [usize; 12],
    pub deaths_by_month: [usize; 12],
    pub births_by_century: Vec<(&'static str, usize)>,
}

fn death_ages(tree: &Tree) -> DeathAges {
    let year = |dates: Option<String>| exact_year(first_date(dates.as_deref()?));
    let ages = tree
        .people()
        .filter_map(|person| {
            let (birth, death) = tree.life_dates(person.id);
            Some(year(death)? - year(birth)?)
        })
        .filter(|age| (0..=120).contains(age))
        .collect::<Vec<_>>();
    let s = SummaryStats::from_values(ages);
    DeathAges {
        count: s.count,
        mean_tenths: s.mean_tenths,
        median: s.median,
        min: s.min,
        max: s.max,
    }
}

/// Extracts a month (1..=12) from an exact ISO (`YYYY-MM-DD`) or GEDCOM (`DD MMM YYYY`) date.
fn exact_month(text: &str) -> Option<usize> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    for bad in [
        "ABT", "EST", "CAL", "BEF", "AFT", "BET", "VERS", "AVANT", "APRES", "APRÈS",
    ] {
        if upper.contains(bad) {
            return None;
        }
    }
    // ISO: YYYY-MM or YYYY-MM-DD
    if let Some((y, rest)) = trimmed.split_once('-')
        && y.len() == 4
        && y.bytes().all(|b| b.is_ascii_digit())
        && let Some(m_str) = rest.split('-').next()
        && let Ok(m) = m_str.parse::<usize>()
        && (1..=12).contains(&m)
    {
        return Some(m);
    }
    // GEDCOM: [DD] MMM YYYY
    let parts: Vec<&str> = upper.split_whitespace().collect();
    let month_tok = match parts.as_slice() {
        [_, m, y] if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) => Some(*m),
        [m, y] if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) => Some(*m),
        _ => None,
    }?;
    let month = match month_tok {
        "JAN" => 1,
        "FEB" => 2,
        "MAR" => 3,
        "APR" => 4,
        "MAY" => 5,
        "JUN" => 6,
        "JUL" => 7,
        "AUG" => 8,
        "SEP" => 9,
        "OCT" => 10,
        "NOV" => 11,
        "DEC" => 12,
        _ => return None,
    };
    Some(month)
}

/// Extracts the normalized primary first name from a person record.
fn primary_first_name(person: &crate::model::Person) -> Option<String> {
    let source = person
        .given_names
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| person.full_name.split_whitespace().next())?;
    let first = source
        .split([' ', ','])
        .map(|s| s.trim_matches(|c: char| !c.is_alphabetic() && c != '-'))
        .find(|s| s.chars().count() >= 2)?;
    normalized_group(first)
}

fn extended_stats(tree: &Tree) -> ExtendedStats {
    let mut out = ExtendedStats {
        death_age_brackets: [
            ("< 15 ans", 0),
            ("15–39 ans", 0),
            ("40–59 ans", 0),
            ("60–79 ans", 0),
            ("80 ans et +", 0),
        ],
        ..ExtendedStats::default()
    };

    let year_of = |dates: Option<String>| exact_year(first_date(dates.as_deref()?));
    let mut birth_years: BTreeMap<crate::model::PersonId, i32> = BTreeMap::new();
    let mut death_years: BTreeMap<crate::model::PersonId, i32> = BTreeMap::new();
    for person in tree.people() {
        let (b, d) = tree.life_dates(person.id);
        if let Some(by) = year_of(b) {
            birth_years.insert(person.id, by);
        }
        if let Some(dy) = year_of(d) {
            death_years.insert(person.id, dy);
        }
    }

    let mut death_male = Vec::new();
    let mut death_female = Vec::new();
    let mut oldest: Vec<(String, i32)> = Vec::new();
    let mut children_mother = Vec::new();
    let mut children_father = Vec::new();
    let mut largest_fam: Vec<(String, usize)> = Vec::new();
    let mut marriage_all = Vec::new();
    let mut marriage_male = Vec::new();
    let mut marriage_female = Vec::new();
    let mut spouse_gaps = Vec::new();
    let mut longest_m: Vec<(String, i32)> = Vec::new();
    let mut first_child_mother = Vec::new();
    let mut first_child_father = Vec::new();
    let mut centuries = [0usize; 6];
    let mut seen_spouse_pairs = std::collections::HashSet::new();

    for person in tree.people() {
        let sex = person.sex_rank(); // 0=M, 1=?, 2=F
        match sex {
            0 => out.sex_male += 1,
            2 => out.sex_female += 1,
            _ => out.sex_unknown += 1,
        }

        if let Some(first) = primary_first_name(person) {
            match sex {
                0 => increment(&mut out.first_names_male, first),
                2 => increment(&mut out.first_names_female, first),
                _ => {}
            }
        }

        if let Some(&by) = birth_years.get(&person.id) {
            let idx = match by {
                ..=1599 => 0,
                1600..=1699 => 1,
                1700..=1799 => 2,
                1800..=1899 => 3,
                1900..=1999 => 4,
                _ => 5,
            };
            centuries[idx] += 1;

            if let Some(&dy) = death_years.get(&person.id) {
                let age = dy - by;
                if (0..=120).contains(&age) {
                    let bidx = match age {
                        ..=14 => 0,
                        15..=39 => 1,
                        40..=59 => 2,
                        60..=79 => 3,
                        _ => 4,
                    };
                    out.death_age_brackets[bidx].1 += 1;
                    match sex {
                        0 => death_male.push(age),
                        2 => death_female.push(age),
                        _ => {}
                    }
                    oldest.push((format!("{} ({by}–{dy})", person.full_name), age));
                }
            }
        }

        // Children per parent + age at 1st child
        let children = tree.children(person.id);
        if !children.is_empty() {
            let n_children = children.len();
            match sex {
                0 => children_father.push(n_children as i32),
                2 => children_mother.push(n_children as i32),
                _ => {}
            }
            largest_fam.push((person.full_name.clone(), n_children));

            if let Some(&p_by) = birth_years.get(&person.id)
                && let Some(first_child_y) = children
                    .iter()
                    .filter_map(|c| birth_years.get(&c.person_id).copied())
                    .min()
            {
                let age = first_child_y - p_by;
                if (12..=85).contains(&age) {
                    match sex {
                        0 => first_child_father.push(age),
                        2 => first_child_mother.push(age),
                        _ => {}
                    }
                }
            }
        }

        // Seasonality & marriage ages
        let mut first_marriage_year: Option<i32> = None;
        for event in tree.events(person.id) {
            let Some(date_str) = event.date.as_deref() else {
                continue;
            };
            let kind = normalized_group(&event.kind);
            match kind.as_deref() {
                Some("naissance" | "bapteme") => {
                    if let Some(m) = exact_month(date_str) {
                        out.births_by_month[m - 1] += 1;
                    }
                }
                Some("deces" | "inhumation") => {
                    if let Some(m) = exact_month(date_str) {
                        out.deaths_by_month[m - 1] += 1;
                    }
                }
                Some("mariage") => {
                    if let Some(m) = exact_month(date_str) {
                        out.marriages_by_month[m - 1] += 1;
                    }
                    if let Some(my) = exact_year(date_str) {
                        first_marriage_year =
                            Some(first_marriage_year.map_or(my, |cur| cur.min(my)));
                    }
                }
                _ => {}
            }
        }
        if let (Some(by), Some(my)) = (birth_years.get(&person.id).copied(), first_marriage_year) {
            let age = my - by;
            if (12..=95).contains(&age) {
                marriage_all.push(age);
                match sex {
                    0 => marriage_male.push(age),
                    2 => marriage_female.push(age),
                    _ => {}
                }
            }
        }

        // Spouse age gap & marriage duration (deduplicated per pair)
        for sp in tree.spouses(person.id) {
            let Some(spouse) = tree.person(sp.person_id) else {
                continue;
            };
            let pair = if person.id < spouse.id {
                (person.id, spouse.id)
            } else {
                (spouse.id, person.id)
            };
            if !seen_spouse_pairs.insert(pair) {
                continue;
            }
            let sp_sex = spouse.sex_rank();
            if let (Some(&b1), Some(&b2)) =
                (birth_years.get(&person.id), birth_years.get(&spouse.id))
            {
                let gap = match (sex, sp_sex) {
                    (0, 2) => Some(b2 - b1), // husband older when born earlier
                    (2, 0) => Some(b1 - b2),
                    _ => None,
                };
                if let Some(g) = gap
                    && (-50..=50).contains(&g)
                {
                    spouse_gaps.push(g);
                }
            }
            if let (Some(my), Some(&d1), Some(&d2)) = (
                first_marriage_year,
                death_years.get(&person.id),
                death_years.get(&spouse.id),
            ) {
                let end = d1.min(d2);
                let dur = end - my;
                if (0..=85).contains(&dur) {
                    longest_m.push((
                        format!("{} × {} ({my}–{end})", person.full_name, spouse.full_name),
                        dur,
                    ));
                }
            }
        }
    }

    oldest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    oldest.truncate(5);
    largest_fam.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    largest_fam.truncate(5);
    longest_m.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    longest_m.truncate(5);

    out.death_age_male = SummaryStats::from_values(death_male);
    out.death_age_female = SummaryStats::from_values(death_female);
    out.oldest_people = oldest;
    out.children_per_mother = SummaryStats::from_values(children_mother);
    out.children_per_father = SummaryStats::from_values(children_father);
    out.largest_families = largest_fam;
    out.marriage_age_all = SummaryStats::from_values(marriage_all);
    out.marriage_age_male = SummaryStats::from_values(marriage_male);
    out.marriage_age_female = SummaryStats::from_values(marriage_female);
    out.spouse_age_gap = SummaryStats::from_values(spouse_gaps);
    out.longest_marriages = longest_m;
    out.first_child_age_mother = SummaryStats::from_values(first_child_mother);
    out.first_child_age_father = SummaryStats::from_values(first_child_father);
    out.births_by_century = vec![
        ("Avant XVIe", centuries[0]),
        ("XVIe s.", centuries[1]),
        ("XVIIe s.", centuries[2]),
        ("XVIIIe s.", centuries[3]),
        ("XIXe s.", centuries[4]),
        ("XXe s. et +", centuries[5]),
    ];
    out
}

/// Broad trades with the words that reveal them; the first match wins.
const TRADE_FAMILIES: [(&str, &[&str]); 6] = [
    (
        "Agriculture",
        &[
            "laboureur",
            "cultivateur",
            "agriculteur",
            "vigneron",
            "berger",
            "fermier",
            "journalier",
            "manoeuvre",
            "jardinier",
            "bucheron",
        ],
    ),
    (
        "Artisanat",
        &[
            "menuisier",
            "charpentier",
            "macon",
            "forgeron",
            "cordonnier",
            "tailleur",
            "tisserand",
            "boulanger",
            "boucher",
            "charron",
            "tonnelier",
            "serrurier",
            "meunier",
            "couturier",
        ],
    ),
    (
        "Commerce",
        &[
            "commercant",
            "marchand",
            "negociant",
            "epicier",
            "aubergiste",
            "cabaretier",
            "hotelier",
            "banquier",
        ],
    ),
    (
        "Industrie & mines",
        &[
            "mineur",
            "ouvrier",
            "metallurg",
            "usine",
            "mecanicien",
            "verrier",
        ],
    ),
    (
        "Administration, santé & service",
        &[
            "fonctionnaire",
            "instituteur",
            "professeur",
            "notaire",
            "avocat",
            "maire",
            "employe",
            "secrétaire",
            "secretaire",
            "militaire",
            "gendarme",
            "domestique",
            "servante",
            "medecin",
            "infirmier",
        ],
    ),
    (
        "Transport",
        &[
            "voiturier",
            "cocher",
            "marin",
            "batelier",
            "cheminot",
            "chauffeur",
        ],
    ),
];

fn trade_families(professions: &BTreeMap<String, usize>) -> Vec<(&'static str, usize)> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (label, count) in professions {
        let lower = label.to_lowercase();
        let family = TRADE_FAMILIES
            .iter()
            .find(|(_, words)| words.iter().any(|word| lower.contains(word)))
            .map_or("Autre", |(family, _)| *family);
        *counts.entry(family).or_default() += *count;
    }
    let mut out = counts.into_iter().collect::<Vec<_>>();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out
}

/// Ancestral depth, generation completeness, and oldest known ancestors from a root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DepthStats {
    pub root_id: PersonId,
    pub root_name: String,
    pub direct_ancestors: usize,
    pub max_gen: usize,
    pub highest_full_gen: usize,
    /// `(gen, theoretical, filled_slots, unique_ids)` for each generation from G0 up to `max_gen` (capped at G14 for slot counting).
    pub generations: Vec<(usize, usize, usize, usize)>,
    /// Oldest reachable ancestor with any birth/baptism/death year (name, year, gen).
    pub oldest_any: Option<(String, i32, usize)>,
    /// Oldest reachable ancestor carrying at least one non-refuted level-A event proof (name, year, gen).
    pub oldest_record_a: Option<(String, i32, usize)>,
}

/// Extracts the first 3- or 4-digit year (e.g. `1150`, `ABT 1480`, `1792-07-15`) for broad chronological ranking.
fn any_year(text: &str) -> Option<i32> {
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            if digits.len() == 4 {
                if let Ok(y) = digits.parse::<i32>()
                    && (500..=2100).contains(&y)
                {
                    return Some(y);
                }
                digits.remove(0);
            }
        } else {
            digits.clear();
        }
    }
    None
}

/// Computes ancestral depth, highest complete generation (0 missing slots), and oldest ancestors.
pub fn depth_stats(tree: &Tree, root_id: PersonId) -> DepthStats {
    let Some(root) = tree.person(root_id) else {
        return DepthStats::default();
    };
    let mut out = DepthStats {
        root_id,
        root_name: root.full_name.clone(),
        ..DepthStats::default()
    };

    // Full BFS for max_gen, direct_ancestors, and oldest ancestors (cycle-safe)
    let mut gen_map: BTreeMap<PersonId, usize> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::new();
    gen_map.insert(root_id, 0);
    queue.push_back(root_id);

    while let Some(pid) = queue.pop_front() {
        let g = gen_map[&pid];
        if g > out.max_gen {
            out.max_gen = g;
        }
        // Check earliest year on person's events
        let mut earliest_any: Option<i32> = None;
        let mut earliest_a: Option<i32> = None;
        for ev in tree.events(pid) {
            let Some(date_str) = ev.date.as_deref() else {
                continue;
            };
            let Some(y) = any_year(date_str) else {
                continue;
            };
            earliest_any = Some(earliest_any.map_or(y, |cur| cur.min(y)));
            let has_a = tree
                .event_evidence(ev.id)
                .iter()
                .any(|e| e.is_record() && !e.is_refuted());
            if has_a {
                earliest_a = Some(earliest_a.map_or(y, |cur| cur.min(y)));
            }
        }
        if let Some(person) = tree.person(pid) {
            if let Some(y) = earliest_any
                && out.oldest_any.as_ref().is_none_or(|(_, oy, _)| y < *oy)
            {
                out.oldest_any = Some((person.full_name.clone(), y, g));
            }
            if let Some(y) = earliest_a
                && out
                    .oldest_record_a
                    .as_ref()
                    .is_none_or(|(_, oy, _)| y < *oy)
            {
                out.oldest_record_a = Some((person.full_name.clone(), y, g));
            }
        }

        for parent in tree.parents(pid) {
            if let std::collections::btree_map::Entry::Vacant(slot) =
                gen_map.entry(parent.person_id)
            {
                slot.insert(g + 1);
                queue.push_back(parent.person_id);
            }
        }
    }
    out.direct_ancestors = gen_map.len().saturating_sub(1);

    // Slot-based completeness table (up to G12 to stay instant on large trees with implexes)
    let mut level = vec![root_id];
    let mut full_broken = false;
    for g in 0..=12usize {
        if level.is_empty() {
            break;
        }
        let theo = 1usize << g;
        let filled = level.len();
        let uniq = level
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len();
        out.generations.push((g, theo, filled, uniq));
        if !full_broken && filled == theo {
            out.highest_full_gen = g;
        } else {
            full_broken = true;
        }
        let mut next = Vec::new();
        for pid in level {
            let mut seen = std::collections::HashSet::new();
            for p in tree.parents(pid) {
                if seen.insert(p.person_id) && seen.len() <= 2 {
                    next.push(p.person_id);
                }
            }
        }
        level = next;
    }

    out
}

/// Computes normalized statistics over all people and their events.
pub fn statistics(tree: &Tree) -> Statistics {
    let mut result = Statistics::default();
    for person in tree.people() {
        let name = person
            .surname
            .as_deref()
            .filter(|surname| !surname.trim().is_empty())
            .unwrap_or(&person.full_name);
        if let Some(key) = normalized_group(name) {
            increment(&mut result.names, key);
        }

        for event in tree.events(person.id) {
            let kind = normalized_group(&event.kind);
            if let Some(key) = kind.clone() {
                increment(&mut result.event_types, key);
            }
            if let Some(place) = event.place.as_deref()
                && let Some(key) = normalized_group(place)
            {
                increment(&mut result.places, key);
            }
            if matches!(
                kind.as_deref(),
                Some("profession" | "occupation" | "metier")
            ) && let Some(details) = event.details.as_deref()
                && let Some(key) = normalized_group(details)
            {
                increment(&mut result.professions, key);
            }
        }
    }
    result.death_ages = death_ages(tree);
    result.trade_families = trade_families(&result.professions);
    result.extended = extended_stats(tree);
    result
}

/// Counts event places by their exact, unnormalized source strings.
///
/// Case, accents and whitespace therefore remain significant. Null and
/// whitespace-only places are ignored; otherwise the original string is kept
/// as the map key, including leading or trailing whitespace.
pub fn raw_place_counts(tree: &Tree) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for person in tree.people() {
        for event in tree.events(person.id) {
            let Some(place) = event.place.as_deref() else {
                continue;
            };
            if place.trim().is_empty() {
                continue;
            }
            increment(&mut counts, place.to_string());
        }
    }
    counts
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlertSeverity {
    Review,
    Contradiction,
}

impl AlertSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Review => "À revoir",
            Self::Contradiction => "Contradiction",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlertKind {
    BirthAfterDeath,
    ParentBornAfterChild,
    ParentAge,
}

impl AlertKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::BirthAfterDeath => "Naissance après le décès du parent",
            Self::ParentBornAfterChild => "Parent né après l’enfant",
            Self::ParentAge => "Écart entre les années de naissance",
        }
    }
}

/// A conservative coherence signal. Every alert is a level-C deduction and
/// keeps the raw dates plus the event/relation IDs needed to inspect sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoherenceAlert {
    pub certainty: char,
    pub severity: AlertSeverity,
    pub kind: AlertKind,
    pub child_id: PersonId,
    pub parent_id: PersonId,
    pub relation_id: i64,
    pub child_event_id: i64,
    pub parent_event_id: i64,
    pub child_date: String,
    pub parent_date: String,
    pub message: String,
}

/// Builds coherence alerts only from exact four-digit years, valid full ISO
/// `YYYY-MM-DD` dates or valid GEDCOM `DD MON YYYY` dates. Approximate,
/// partial, ranged, textual and impossible dates are ignored rather than being
/// turned into uncertain contradictions. Comparisons deliberately use years.
///
/// Birth-after-death follows the biological rule (Michel, 31/12/2026): a
/// child can be born the very day of the mother's death, and up to about
/// nine months after the father's. At year granularity: a birth the year
/// after the mother's death is a contradiction; for a father (or unknown
/// sex) only a birth more than one year after the death is.
pub fn coherence_alerts(tree: &Tree) -> Vec<CoherenceAlert> {
    let mut alerts = BTreeMap::new();
    for child in tree.people() {
        let child_births = tree
            .events(child.id)
            .iter()
            .filter(|event| {
                is_birth_kind(&event.kind) && event.date.as_deref().and_then(alert_year).is_some()
            })
            .collect::<Vec<_>>();
        if child_births.is_empty() {
            continue;
        }

        for parent in tree.parents(child.id) {
            // Règle biologique (Michel, 31/12/2026) : un enfant peut naître
            // le jour du décès de sa mère, et jusqu'à ~9 mois après celui de
            // son père. À granularité annuelle : alerte dès l'année suivant
            // le décès de la mère ; pour le père (ou sexe inconnu), seulement
            // au-delà d'un an (fenêtre posthume).
            let sexe = tree
                .person(parent.person_id)
                .and_then(|person| person.sex.as_deref())
                .map(str::trim);
            let est_mere = sexe
                .map(|s| s.eq_ignore_ascii_case("f"))
                .unwrap_or(false);
            let sexe_connu = sexe.map(|s| !s.is_empty()).unwrap_or(false);
            let delai_posthume = if est_mere { 0 } else { 1 };
            let parent_events = tree.events(parent.person_id);
            for child_event in &child_births {
                let child_date = child_event.date.as_deref().unwrap_or("");
                let Some(child_year) = alert_year(child_date) else {
                    continue;
                };
                for parent_event in parent_events {
                    let parent_date = parent_event.date.as_deref().unwrap_or("");
                    let Some(parent_year) = alert_year(parent_date) else {
                        continue;
                    };
                    match normalize(&parent_event.kind).as_str() {
                        "deces" | "death" | "deat"
                            if child_year > parent_year + delai_posthume =>
                        {
                            let qualite = match (est_mere, sexe_connu) {
                                (true, _) => "sa mère",
                                (false, true) => "son père",
                                (false, false) => "son parent (sexe inconnu)",
                            };
                            let regle = if est_mere {
                                "biologiquement impossible au-delà du jour du décès"
                            } else {
                                "au-delà de la fenêtre posthume (~9 mois)"
                            };
                            insert_alert(
                                &mut alerts,
                                CoherenceAlert {
                                    certainty: 'C',
                                    severity: AlertSeverity::Contradiction,
                                    kind: AlertKind::BirthAfterDeath,
                                    child_id: child.id,
                                    parent_id: parent.person_id,
                                    relation_id: parent.relation_id,
                                    child_event_id: child_event.id,
                                    parent_event_id: parent_event.id,
                                    child_date: child_date.to_string(),
                                    parent_date: parent_date.to_string(),
                                    message: format!(
                                        "Naissance de l’enfant en {child_year}, après le décès de {qualite} en {parent_year} : {regle}."
                                    ),
                                },
                            );
                        }
                        "naissance" | "birth" | "birt" => {
                            let difference = child_year - parent_year;
                            let severity = if difference < 0 {
                                Some(AlertSeverity::Contradiction)
                            } else if !(16..=60).contains(&difference) {
                                Some(AlertSeverity::Review)
                            } else {
                                None
                            };
                            let Some(severity) = severity else {
                                continue;
                            };
                            let message = if difference < 0 {
                                format!(
                                    "Année de naissance du parent ({parent_year}) postérieure à celle de l’enfant ({child_year})."
                                )
                            } else {
                                format!(
                                    "Écart de {difference} ans entre les naissances du parent et de l’enfant ; seuils de revue : moins de 16 ans ou plus de 60 ans."
                                )
                            };
                            insert_alert(
                                &mut alerts,
                                CoherenceAlert {
                                    certainty: 'C',
                                    severity,
                                    kind: if difference < 0 {
                                        AlertKind::ParentBornAfterChild
                                    } else {
                                        AlertKind::ParentAge
                                    },
                                    child_id: child.id,
                                    parent_id: parent.person_id,
                                    relation_id: parent.relation_id,
                                    child_event_id: child_event.id,
                                    parent_event_id: parent_event.id,
                                    child_date: child_date.to_string(),
                                    parent_date: parent_date.to_string(),
                                    message,
                                },
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let mut result = alerts.into_values().collect::<Vec<_>>();
    result.sort_by(|left, right| {
        right
            .severity
            .cmp(&left.severity)
            .then(left.child_id.cmp(&right.child_id))
            .then(left.parent_id.cmp(&right.parent_id))
            .then(left.kind.cmp(&right.kind))
            .then(left.relation_id.cmp(&right.relation_id))
            .then(left.child_event_id.cmp(&right.child_event_id))
            .then(left.parent_event_id.cmp(&right.parent_event_id))
    });
    result
}

fn insert_alert(
    alerts: &mut BTreeMap<(AlertKind, PersonId, PersonId, i64, i64, i64), CoherenceAlert>,
    alert: CoherenceAlert,
) {
    let key = (
        alert.kind,
        alert.child_id,
        alert.parent_id,
        alert.relation_id,
        alert.child_event_id,
        alert.parent_event_id,
    );
    if let Some(existing) = alerts.get_mut(&key) {
        if alert.severity > existing.severity {
            *existing = alert;
        }
    } else {
        alerts.insert(key, alert);
    }
}

/// Returns a year only for an exact four-digit year, a valid full ISO date or
/// a valid GEDCOM day-month-year date. Partial and impossible dates are rejected.
fn alert_year(date: &str) -> Option<i32> {
    let date = date.trim();
    if date.len() == 4 && date.bytes().all(|byte| byte.is_ascii_digit()) {
        return parse_year(date);
    }

    let parts = date.split_whitespace().collect::<Vec<_>>();
    if parts.len() == 3 {
        if !(1..=2).contains(&parts[0].len()) || !parts[0].bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let day = parts[0].parse::<u8>().ok()?;
        let month = gedcom_month(parts[1])?;
        let year = parse_year(parts[2])?;
        return valid_date(year, month, day).then_some(year);
    }

    let parts = date.split('-').collect::<Vec<_>>();
    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let year = parse_year(parts[0])?;
    let month = parts[1].parse::<u8>().ok()?;
    let day = parts[2].parse::<u8>().ok()?;
    valid_date(year, month, day).then_some(year)
}

fn parse_year(date: &str) -> Option<i32> {
    if date.len() != 4 || !date.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year = date.parse::<i32>().ok()?;
    (year > 0).then_some(year)
}

fn valid_date(year: i32, month: u8, day: u8) -> bool {
    day > 0 && day <= days_in_month(year, month)
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 400 == 0 || (year % 4 == 0 && year % 100 != 0) => 29,
        2 => 28,
        _ => 0,
    }
}

fn gedcom_month(month: &str) -> Option<u8> {
    match month.to_ascii_uppercase().as_str() {
        "JAN" => Some(1),
        "FEB" => Some(2),
        "MAR" => Some(3),
        "APR" => Some(4),
        "MAY" => Some(5),
        "JUN" => Some(6),
        "JUL" => Some(7),
        "AUG" => Some(8),
        "SEP" => Some(9),
        "OCT" => Some(10),
        "NOV" => Some(11),
        "DEC" => Some(12),
        _ => None,
    }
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

fn ancestor_distances(tree: &Tree, id: PersonId) -> HashMap<PersonId, usize> {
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

fn person_sort_name(tree: &Tree, id: PersonId) -> String {
    tree.person(id)
        .map(|person| normalize(&person.full_name))
        .unwrap_or_default()
}

fn normalized_group(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(normalize(value))
    }
}

fn increment(counts: &mut BTreeMap<String, usize>, key: String) {
    *counts.entry(key).or_default() += 1;
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use rusqlite::Connection;

    use super::*;

    struct Fixture {
        tree: Tree,
        path: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn fixture() -> Fixture {
        fixture_with_extra_sql("")
    }

    fn fixture_with_extra_sql(extra_sql: &str) -> Fixture {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "arbre-gpui-view-model-{}-{unique}.db",
            std::process::id()
        ));
        let connection = Connection::open(&path).unwrap();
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
                INSERT INTO persons (id, gedcom_id, full_name, given_names, surname) VALUES
                    (1, '@I1@', 'Élise Durand', 'Élise', 'Durand'),
                    (2, '@I2@', 'Jean Durand', 'Jean', 'Durand'),
                    (3, '@I3@', 'Anne Martin', 'Anne', 'Martin'),
                    (4, '@I4@', 'Marc Durand', 'Marc', 'Durand'),
                    (5, '@I5@', 'Louis Durand', 'Louis', 'Durand'),
                    (6, '@I6@', 'Anna Autre', 'Anna', NULL),
                    (7, '@I7@', 'Paul Durand', 'Paul', 'Durand'),
                    (8, '@I8@', 'Chloé Durand', 'Chloé', 'Durand'),
                    (9, '@I9@', 'Nora Durand', 'Nora', 'Durand'),
                    (10, '@I10@', 'Jules Durand', 'Jules', 'Durand'),
                    (11, '@I11@', 'Henry Durand', 'Henry', 'Durand');
                INSERT INTO events VALUES
                    (10, 1, 'naissance', '1900-05-06', 'Lyon', NULL),
                    (11, 1, 'décès', 'vers 1980', 'Paris', NULL),
                    (12, 1, 'profession', NULL, 'Lyon ', 'Boulanger'),
                    (13, 2, 'naissance', '1875', 'lyon', NULL),
                    (14, 2, 'profession', '1900', NULL, 'boulanger'),
                    (15, 3, 'Naissance', NULL, 'Lyon', NULL),
                    (16, 5, 'baptême', '1901', 'Lyon', NULL),
                    (17, 9, 'naissance', '1930', 'Paris', NULL),
                    (18, 6, 'naissance', '1950', 'Lyon', NULL),
                    (19, 7, 'naissance', '1898', 'Lyon', NULL),
                    (20, 8, 'naissance', '1899', 'lyon', NULL),
                    (21, 4, 'profession', NULL, NULL, NULL),
                    (22, 11, 'naissance', '1850', 'Lyon', NULL);
                INSERT INTO relations VALUES
                    (20, 2, 1, 'parent'),
                    (21, 3, 1, 'parent'),
                    (22, 1, 4, 'époux'),
                    (23, 1, 5, 'parent'),
                    (24, 2, 7, 'parent'),
                    (25, 3, 7, 'parent'),
                    (26, 2, 8, 'parent'),
                    (27, 7, 9, 'parent'),
                    (28, 9, 10, 'parent'),
                    (29, 11, 2, 'parent'),
                    (90, 1, 6, 'frere');
                ",
            )
            .unwrap();
        connection.execute_batch(extra_sql).unwrap();
        drop(connection);
        let tree = Tree::load(&path).unwrap();
        Fixture { tree, path }
    }

    fn layout_node(
        route: &[usize],
        parent_route: Option<&[usize]>,
        generation: usize,
    ) -> BranchNode {
        BranchNode {
            person_id: 1,
            generation,
            route: route.to_vec(),
            parent_route: parent_route.map(|route| route.to_vec()),
            link: None,
        }
    }

    #[test]
    fn branch_is_breadth_first_with_stable_routes_and_limits() {
        let fixture = fixture();
        let nodes = branch(&fixture.tree, 1, BranchDirection::Ancestors, 3, 4);
        assert_eq!(
            nodes.iter().map(|node| node.person_id).collect::<Vec<_>>(),
            vec![1, 3, 2, 11]
        );
        assert_eq!(
            nodes.iter().map(|node| node.generation).collect::<Vec<_>>(),
            vec![0, 1, 1, 2]
        );
        assert_eq!(nodes[0].route, Vec::<usize>::new());
        assert_eq!(nodes[0].parent_route, None);
        assert_eq!(nodes[1].route, vec![0]);
        assert_eq!(nodes[1].parent_route, Some(vec![]));
        assert_eq!(nodes[3].route, vec![1, 0]);
        assert_eq!(nodes[3].parent_route, Some(vec![1]));
        assert_eq!(nodes[0].link, None);
        assert_eq!(
            nodes[1].link,
            Some(BranchLink {
                relation_id: 21,
                parent_id: 3,
                child_id: 1,
            })
        );

        assert_eq!(
            branch(&fixture.tree, 1, BranchDirection::Ancestors, 0, 10).len(),
            1
        );
        assert!(branch(&fixture.tree, 1, BranchDirection::Ancestors, 3, 0).is_empty());
        assert!(branch(&fixture.tree, 999, BranchDirection::Ancestors, 3, 10).is_empty());
        let descendants = branch(&fixture.tree, 2, BranchDirection::Descendants, 1, 3);
        assert_eq!(
            descendants
                .iter()
                .map(|node| node.person_id)
                .collect::<Vec<_>>(),
            vec![2, 8, 1]
        );
        assert_eq!(
            descendants[1].link,
            Some(BranchLink {
                relation_id: 26,
                parent_id: 2,
                child_id: 8,
            })
        );
    }

    #[test]
    fn ancestor_coverage_counts_read_links_among_all() {
        let fixture = fixture_with_extra_sql(
            "INSERT INTO evidence (claim, relation_id, certainty, notes) VALUES
                ('lu', 29, 'A', NULL),
                ('refute', 20, 'A', '[RÉFUTÉ] essai');",
        );
        let proofs = ProofIndex::build(&fixture.tree);
        // Person 2 (born 1875) has one parent, person 11: that link was read.
        assert_eq!(
            ancestor_coverage(&fixture.tree, &proofs, 2),
            AncestorCoverage { read: 1, public: 1 }
        );
        // Person 1 (born 1900) has two parents plus one grand-parent: three
        // links, one read (relation 29); the refuted proof of relation 20
        // does not count as read.
        assert_eq!(
            ancestor_coverage(&fixture.tree, &proofs, 1),
            AncestorCoverage { read: 1, public: 3 }
        );
    }

    #[test]
    fn grandparent_branches_follow_the_first_two_steps() {
        assert_eq!(grandparent_branch(&[]), None);
        assert_eq!(grandparent_branch(&[0]), Some(0));
        assert_eq!(grandparent_branch(&[1]), Some(2));
        assert_eq!(grandparent_branch(&[0, 1, 0]), Some(1));
        assert_eq!(grandparent_branch(&[1, 1]), Some(3));
    }

    #[test]
    fn ancestor_fan_keeps_sides_gaps_and_repeated_ancestors() {
        // 1: father Jean (2), mother Anne (3). Henry (11) is the father of both.
        let fixture = fixture_with_extra_sql(
            "UPDATE persons SET sex = 'M' WHERE id IN (2, 11);
             UPDATE persons SET sex = 'F' WHERE id = 3;
             INSERT INTO relations VALUES (98, 11, 3, 'parent');",
        );
        let fan = ancestor_fan(&fixture.tree, 1, 2, 100);
        let at = |route: &[usize]| {
            fan.nodes
                .iter()
                .find(|node| node.route == route)
                .map(|node| node.person_id)
        };
        assert_eq!((at(&[0]), at(&[1])), (Some(2), Some(3)));
        assert_eq!((at(&[0, 0]), at(&[1, 0])), (Some(11), Some(11)));
        assert_eq!(fan.repeated, HashSet::from([vec![1, 0]]));
        assert_eq!(fan.missing, vec![vec![0, 1], vec![1, 1]]);
        assert_eq!(fixture.tree.parents(1)[0].person_id, 2);
    }

    #[test]
    fn ancestor_fan_puts_a_lone_mother_on_her_side_and_stops_loops() {
        let fixture = fixture_with_extra_sql(
            "UPDATE persons SET sex = 'F' WHERE id = 11;
             INSERT INTO relations VALUES (99, 1, 11, 'parent');",
        );
        let fan = ancestor_fan(&fixture.tree, 2, 20, 500);
        assert_eq!(fan.nodes[1].person_id, 11);
        assert_eq!(fan.nodes[1].route, vec![1]);
        assert!(fan.missing.contains(&vec![0]));
        // 2 <- 11 <- 1 <- (2, 3): 2 is not drawn again above themself.
        assert_eq!(
            fan.nodes.iter().filter(|node| node.person_id == 2).count(),
            1
        );
        assert!(ancestor_fan(&fixture.tree, 999, 3, 10).nodes.is_empty());
        assert_eq!(ancestor_fan(&fixture.tree, 1, 9, 2).nodes.len(), 2);
    }

    #[test]
    fn branch_prevents_cycles() {
        let fixture = fixture_with_extra_sql("INSERT INTO relations VALUES (99, 1, 11, 'parent');");
        let nodes = branch(&fixture.tree, 1, BranchDirection::Ancestors, 20, 50);
        let ids: Vec<PersonId> = nodes.iter().map(|node| node.person_id).collect();
        assert_eq!(ids, vec![1, 3, 2, 11]);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    }

    #[test]
    fn subtree_layout_centers_parents_and_reserves_sibling_subtrees() {
        let nodes = vec![
            layout_node(&[], None, 0),
            layout_node(&[0], Some(&[]), 1),
            layout_node(&[1], Some(&[]), 1),
            layout_node(&[0, 0], Some(&[0]), 2),
            layout_node(&[0, 1], Some(&[0]), 2),
            layout_node(&[1, 0], Some(&[1]), 2),
        ];
        let positions = subtree_layout(&nodes, 100., 20.);

        let at = |route: &[usize]| positions.get(route).copied();
        assert_eq!(at(&[0, 0]), Some(50.));
        assert_eq!(at(&[0, 1]), Some(170.));
        assert_eq!(at(&[0]), Some(110.));
        assert_eq!(at(&[1, 0]), Some(290.));
        assert_eq!(at(&[1]), Some(290.));
        assert_eq!(at(&[]), Some(200.));
        assert_eq!(positions.len(), nodes.len());
    }

    #[test]
    fn subtree_layout_handles_empty_and_single_chain_branches() {
        assert!(subtree_layout(&[], 100., 20.).is_empty());
        let nodes = vec![
            layout_node(&[], None, 0),
            layout_node(&[0], Some(&[]), 1),
            layout_node(&[0, 0], Some(&[0]), 2),
        ];
        let positions = subtree_layout(&nodes, 100., 20.);
        let at = |route: &[usize]| positions.get(route).copied();
        assert_eq!(at(&[]), Some(50.));
        assert_eq!(at(&[0]), Some(50.));
        assert_eq!(at(&[0, 0]), Some(50.));
    }

    #[test]
    fn proof_index_separates_own_events_relations_and_refuted_proofs() {
        let fixture = fixture_with_extra_sql(
            "
            UPDATE events SET date = '1890-05-06' WHERE id = 10;
            UPDATE events SET date = '1890' WHERE id IN (17, 18);
            INSERT INTO sources (id, label, reference) VALUES
                (1, 'Acte de naissance', 'cote 1'),
                (2, 'Arbre en ligne', 'référence 2');
            INSERT INTO evidence (id, claim, event_id, relation_id, source_id, certainty, notes) VALUES
                (1, 'naissance lue', 10, NULL, 1, 'A', NULL),
                (2, 'parent confirmé', NULL, 20, 2, 'B', NULL),
                (3, 'parent déduit', NULL, 23, 2, 'C', NULL),
                (4, 'niveau inconnu', 11, NULL, 1, 'X', NULL),
                (5, 'parent réfuté', NULL, 21, 2, 'A', '  [RÉFUTÉ PAR A n°99]'),
                (6, 'écart conservé', NULL, 20, 2, 'C', '[ECART] à examiner'),
                (7, 'naissance réfutée', 13, NULL, 1, 'A', '[refute]');
            ",
        );
        let index = ProofIndex::build(&fixture.tree);

        assert_eq!(index.relation_level(20), ProofLevel::B);
        assert_eq!(index.relation_level(21), ProofLevel::None);
        assert_eq!(index.relation_level(23), ProofLevel::C);
        assert_eq!(index.relation_level(999), ProofLevel::None);
        assert_eq!(
            best_proof_level(fixture.tree.event_evidence(13)),
            ProofLevel::None
        );
        assert_eq!(ProofLevel::from_certainty(" a "), ProofLevel::A);
        assert_eq!(ProofLevel::from_certainty("b"), ProofLevel::B);
        assert_eq!(ProofLevel::from_certainty(" X "), ProofLevel::Unrecognized);

        assert_eq!(index.people.total, 11);
        assert_eq!(index.people.a, 1);
        assert_eq!(index.people.b, 0);
        assert_eq!(index.people.c, 0);
        assert_eq!(index.people.unlinked, 10);

        assert_eq!(index.events.total, 13);
        assert_eq!(index.events.a, 1);
        assert_eq!(index.events.unrecognized, 1);
        assert_eq!(index.events.unlinked, 11);

        assert_eq!(index.relations.total, 10);
        assert_eq!(index.relations.b, 1);
        assert_eq!(index.relations.c, 1);
        assert_eq!(index.relations.unlinked, 8);
        for counts in [index.people, index.events, index.relations] {
            assert_eq!(
                counts.a + counts.b + counts.c + counts.unrecognized + counts.unlinked,
                counts.total
            );
        }
    }

    #[test]
    fn proof_index_counts_recent_persons_like_the_others() {
        let fixture = fixture();
        let index = ProofIndex::build(&fixture.tree);
        // No evidence in the fixture: every person, event and relation is
        // counted at level None, including the recently born ones (1, 6, 9).
        assert_eq!(index.people.total, 11);
        assert_eq!(index.people.unlinked, 11);
        assert_eq!(index.events.total, 13);
        assert_eq!(index.events.unlinked, 13);
        assert_eq!(index.relations.total, 10);
        assert_eq!(index.relations.unlinked, 10);
        for counts in [index.people, index.events, index.relations] {
            assert_eq!(
                counts.a + counts.b + counts.c + counts.unrecognized + counts.unlinked,
                counts.total
            );
        }
    }

    #[test]
    fn coherence_alerts_are_conservative_and_keep_source_ids() {
        let fixture = fixture_with_extra_sql(
            "
            INSERT INTO persons (id, gedcom_id, full_name, given_names, surname, sex) VALUES
                (12, '@I12@', 'Enfant Docteur', 'Enfant', 'Docteur', NULL),
                (13, '@I13@', 'Parent Docteur', 'Parent', 'Docteur', 'F'),
                (14, '@I14@', 'Enfant Jeune', 'Enfant', 'Jeune', NULL),
                (15, '@I15@', 'Parent Jeune', 'Parent', 'Jeune', NULL),
                (16, '@I16@', 'Enfant Age', 'Enfant', 'Age', NULL),
                (17, '@I17@', 'Parent Age', 'Parent', 'Age', NULL),
                (18, '@I18@', 'Enfant Approximatif', 'Enfant', 'Approximatif', NULL),
                (19, '@I19@', 'Parent Approximatif', 'Parent', 'Approximatif', NULL);
            INSERT INTO events VALUES
                (30, 12, 'naissance', '1800-01-01', NULL, NULL),
                (31, 13, 'naissance', '1780', NULL, NULL),
                (32, 13, 'décès', '1799-12-31', NULL, NULL),
                (33, 14, 'naissance', '1805', NULL, NULL),
                (34, 15, 'naissance', '1790', NULL, NULL),
                (35, 16, 'naissance', '1895-01-01', NULL, NULL),
                (36, 17, 'naissance', '1830', NULL, NULL),
                (37, 18, 'naissance', '1800', NULL, NULL),
                (38, 19, 'décès', 'vers 1790', NULL, NULL);
            INSERT INTO relations VALUES
                (30, 13, 12, 'parent'),
                (31, 15, 14, 'parent'),
                (32, 17, 16, 'parent'),
                (33, 19, 18, 'parent');
            ",
        );
        let alerts = coherence_alerts(&fixture.tree);

        assert_eq!(alerts.len(), 3);
        assert_eq!(alerts[0].severity, AlertSeverity::Contradiction);
        assert_eq!(alerts[0].kind, AlertKind::BirthAfterDeath);
        assert_eq!(alerts[0].certainty, 'C');
        assert_eq!(alerts[0].child_id, 12);
        assert_eq!(alerts[0].parent_id, 13);
        assert_eq!(alerts[0].child_event_id, 30);
        assert_eq!(alerts[0].parent_event_id, 32);
        assert_eq!(alerts[0].relation_id, 30);
        assert_eq!(alerts[0].child_date, "1800-01-01");
        assert_eq!(alerts[0].parent_date, "1799-12-31");

        assert_eq!(alerts[1].child_id, 14);
        assert_eq!(alerts[1].severity, AlertSeverity::Review);
        assert!(alerts[1].message.contains("15 ans"));
        assert_eq!(alerts[2].child_id, 16);
        assert!(alerts[2].message.contains("65 ans"));
        assert!(alerts.iter().all(|alert| alert.child_id != 18));

        assert_eq!(alert_year("1900"), Some(1900));
        assert_eq!(alert_year("01 APR 1680"), Some(1680));
        assert_eq!(alert_year("1900-05-06"), Some(1900));
        assert_eq!(alert_year("2000-02-29"), Some(2000));
        assert_eq!(alert_year("29 FEB 2000"), Some(2000));
        assert_eq!(alert_year("1900-05"), None);
        assert_eq!(alert_year("1900-5-6"), None);
        assert_eq!(alert_year("1900-02-31"), None);
        assert_eq!(alert_year("1900-02-29"), None);
        assert_eq!(alert_year("31 FEB 1900"), None);
        assert_eq!(alert_year("vers 1980"), None);
        assert_eq!(alert_year("ABT 1900"), None);
        assert_eq!(alert_year("1900-1901"), None);
        assert_eq!(alert_year("22 jier 1889"), None);
        assert_eq!(alert_year("1900-13-01"), None);
        assert_eq!(alert_year("0000"), None);
    }

    #[test]
    fn coherence_alerts_keep_distinct_event_pairs() {
        let fixture = fixture_with_extra_sql(
            "
            INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
                (12, '@I12@', 'Enfant Doublon', NULL),
                (13, '@I13@', 'Parent Doublon', 'F');
            INSERT INTO events VALUES
                (30, 12, 'naissance', '1800-01-01', NULL, NULL),
                (31, 13, 'décès', '1799-12-31', NULL, NULL),
                (32, 13, 'décès', '1798-01-01', NULL, NULL);
            INSERT INTO relations VALUES (30, 13, 12, 'parent');
            ",
        );
        let alerts = coherence_alerts(&fixture.tree);
        assert_eq!(alerts.len(), 2);
        assert!(
            alerts
                .iter()
                .all(|alert| alert.severity == AlertSeverity::Contradiction)
        );
        assert_eq!(
            alerts
                .iter()
                .map(|alert| alert.parent_event_id)
                .collect::<Vec<_>>(),
            vec![31, 32]
        );
    }

    #[test]
    fn coherence_alerts_recognize_english_and_gedcom_event_kinds() {
        let fixture = fixture_with_extra_sql(
            "
            INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
                (12, '@I12@', 'Enfant Alias', NULL),
                (13, '@I13@', 'Parent Alias', 'F');
            INSERT INTO events VALUES
                (30, 12, 'BIRT', '1800-01-01', NULL, NULL),
                (31, 13, 'DEAT', '1799-12-31', NULL, NULL),
                (32, 13, 'birth', '1780', NULL, NULL);
            INSERT INTO relations VALUES (30, 13, 12, 'parent');
            ",
        );
        let alerts = coherence_alerts(&fixture.tree);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].kind, AlertKind::BirthAfterDeath);
        assert_eq!(alerts[0].child_event_id, 30);
        assert_eq!(alerts[0].parent_event_id, 31);
    }

    #[test]
    fn coherence_alerts_include_recent_children_and_parents() {
        let fixture = fixture_with_extra_sql(
            "
            INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
                (20, '@I20@', 'Enfant récent', NULL),
                (21, '@I21@', 'Parent public', 'F'),
                (22, '@I22@', 'Enfant public', NULL),
                (23, '@I23@', 'Parent récent', NULL);
            INSERT INTO events VALUES
                (40, 20, 'naissance', '1900', NULL, NULL),
                (41, 21, 'décès', '1899', NULL, NULL),
                (42, 22, 'naissance', '1800', NULL, NULL),
                (43, 23, 'décès', '1799', NULL, NULL),
                (44, 23, 'naissance', '1900', NULL, NULL);
            INSERT INTO relations VALUES
                (40, 21, 20, 'parent'),
                (41, 23, 22, 'parent');
            ",
        );
        let alerts = coherence_alerts(&fixture.tree);
        // The pairs involving recently born persons are analyzed like the others.
        assert!(alerts.iter().any(|alert| alert.child_id == 20));
        assert!(alerts.iter().any(|alert| alert.child_id == 22));
    }

    #[test]
    fn coherence_alerts_applique_la_regle_mere_pere() {
        // Règle biologique (Michel, 31/12/2026) : naissance possible le jour
        // du décès de la mère, jusqu'à ~9 mois après celui du père.
        let fixture = fixture_with_extra_sql(
            "
            INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
                (30, '@I30@', 'Enfant Posthume', NULL),
                (31, '@I31@', 'Père Posthume', 'M'),
                (32, '@I32@', 'Enfant Trop Tard', NULL),
                (33, '@I33@', 'Père Trop Tard', 'M'),
                (34, '@I34@', 'Enfant Mere Meme Annee', NULL),
                (35, '@I35@', 'Mère Même Année', 'F'),
                (36, '@I36@', 'Enfant Mere Annee Suivante', NULL),
                (37, '@I37@', 'Mère Année Suivante', 'F'),
                (38, '@I38@', 'Enfant Sexe Inconnu', NULL),
                (39, '@I39@', 'Parent Sexe Inconnu', NULL);
            INSERT INTO events VALUES
                (50, 30, 'naissance', '1701', NULL, NULL),
                (51, 31, 'décès', '1700', NULL, NULL),
                (52, 32, 'naissance', '1702', NULL, NULL),
                (53, 33, 'décès', '1700', NULL, NULL),
                (54, 34, 'naissance', '1700', NULL, NULL),
                (55, 35, 'décès', '1700', NULL, NULL),
                (56, 36, 'naissance', '1701', NULL, NULL),
                (57, 37, 'décès', '1700', NULL, NULL),
                (58, 38, 'naissance', '1701', NULL, NULL),
                (59, 39, 'décès', '1700', NULL, NULL);
            INSERT INTO relations VALUES
                (50, 31, 30, 'parent'),
                (51, 33, 32, 'parent'),
                (52, 35, 34, 'parent'),
                (53, 37, 36, 'parent'),
                (54, 39, 38, 'parent');
            ",
        );
        let alerts = coherence_alerts(&fixture.tree);
        let naissances_apres_deces: Vec<_> = alerts
            .iter()
            .filter(|alert| alert.kind == AlertKind::BirthAfterDeath)
            .collect();

        // Père décédé en 1700, enfant né en 1701 : possible (fenêtre
        // posthume ~9 mois) → pas d'alerte.
        assert!(!alerts.iter().any(|alert| alert.child_id == 30));
        // Père décédé en 1700, enfant né en 1702 : au-delà → alerte.
        assert!(
            alerts
                .iter()
                .any(|alert| alert.child_id == 32 && alert.kind == AlertKind::BirthAfterDeath)
        );
        // Mère décédée en 1700, enfant né la même année : possible (jour du
        // décès) → pas d'alerte.
        assert!(!alerts.iter().any(|alert| alert.child_id == 34));
        // Mère décédée en 1700, enfant né en 1701 : impossible → alerte.
        assert!(
            alerts
                .iter()
                .any(|alert| alert.child_id == 36 && alert.kind == AlertKind::BirthAfterDeath)
        );
        // Sexe inconnu : règle du père (fenêtre d'un an) → 1701 sans alerte.
        assert!(!alerts.iter().any(|alert| alert.child_id == 38));
        assert_eq!(naissances_apres_deces.len(), 2);
        // Le message nomme la mère ou le père.
        assert!(
            naissances_apres_deces
                .iter()
                .any(|alert| alert.message.contains("sa mère"))
        );
        assert!(
            naissances_apres_deces
                .iter()
                .any(|alert| alert.message.contains("son père"))
        );
    }

    #[test]
    fn siblings_are_inferred_from_full_and_half_shared_parents() {
        let fixture = fixture();
        assert_eq!(siblings(&fixture.tree, 1), vec![8, 7]);
        assert_eq!(siblings(&fixture.tree, 7), vec![8, 1]);
        assert!(siblings(&fixture.tree, 6).is_empty());
        assert!(siblings(&fixture.tree, 999).is_empty());
    }

    #[test]
    fn timeline_keeps_raw_dates_and_sorts_only_by_extracted_years() {
        let fixture = fixture_with_extra_sql(
            "UPDATE events SET date = '1890-05-06' WHERE id = 10;
             UPDATE events SET date = '1890' WHERE id IN (17, 18);",
        );
        let entries = timeline(&fixture.tree, 1);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.sort_year)
                .collect::<Vec<_>>(),
            vec![
                Some(1875),
                Some(1890),
                Some(1898),
                Some(1899),
                Some(1900),
                Some(1901),
                Some(1980),
                None,
                None,
                None,
            ]
        );
        let death = entries.iter().find(|entry| entry.event_id == 11).unwrap();
        assert_eq!(death.date.as_deref(), Some("vers 1980"));
        assert_eq!(death.sort_year, Some(1980));
        assert!(
            entries
                .iter()
                .all(|entry| !matches!(entry.person_id, 6 | 9 | 10 | 11))
        );
        assert!(timeline(&fixture.tree, 999).is_empty());
    }

    #[test]
    fn timeline_includes_recent_persons_and_their_relatives_events() {
        let fixture = fixture();
        let entries = timeline(&fixture.tree, 2);
        // Family of person 2: persons 1, 2, 7, 8, 11 and their 8 events.
        assert_eq!(entries.len(), 8);
        // Person 1 (born 1900) is a child of person 2: their events are listed.
        assert!(entries.iter().any(|entry| entry.person_id == 1));
        // Person 6 (born 1950) has one event, listed like any other.
        assert_eq!(timeline(&fixture.tree, 6).len(), 1);
        assert!(timeline(&fixture.tree, 999).is_empty());
    }

    #[test]
    fn statistics_group_normalized_values_but_raw_places_do_not() {
        let fixture = fixture();
        let statistics = statistics(&fixture.tree);
        assert_eq!(statistics.names.get("durand"), Some(&9));
        assert_eq!(statistics.names.get("martin"), Some(&1));
        assert_eq!(statistics.names.get("anna autre"), Some(&1));
        assert_eq!(statistics.places.get("lyon"), Some(&9));
        assert_eq!(statistics.places.get("paris"), Some(&2));
        assert_eq!(statistics.professions.get("boulanger"), Some(&2));
        assert_eq!(statistics.event_types.get("naissance"), Some(&8));
        assert_eq!(statistics.event_types.get("profession"), Some(&3));

        let raw = raw_place_counts(&fixture.tree);
        assert_eq!(raw.get("Lyon"), Some(&6));
        assert_eq!(raw.get("Lyon "), Some(&1));
        assert_eq!(raw.get("lyon"), Some(&2));
        assert_eq!(raw.get("Paris"), Some(&2));
        assert_eq!(raw.values().sum::<usize>(), 11);
    }

    #[test]
    fn shortest_path_is_minimal_directed_and_keeps_relation_ids() {
        let fixture = fixture();
        let path = shortest_path(&fixture.tree, 5, 9).unwrap();
        assert_eq!(path.len(), 4);
        assert_eq!(
            path.iter().map(|step| step.direction).collect::<Vec<_>>(),
            vec![
                PathDirection::Parent,
                PathDirection::Parent,
                PathDirection::Child,
                PathDirection::Child,
            ]
        );
        assert_eq!(
            path.iter().map(|step| step.relation_id).collect::<Vec<_>>(),
            vec![23, 21, 25, 27]
        );
        assert_eq!((path[0].from, path[0].to), (5, 1));
        assert_eq!((path[3].from, path[3].to), (7, 9));

        let spouse = shortest_path(&fixture.tree, 1, 4).unwrap();
        assert_eq!(spouse.len(), 1);
        assert_eq!(spouse[0].direction, PathDirection::Spouse);
        assert_eq!(spouse[0].relation_id, 22);
        assert_eq!(shortest_path(&fixture.tree, 1, 1), Some(vec![]));
        assert_eq!(shortest_path(&fixture.tree, 1, 6), None);
        assert_eq!(shortest_path(&fixture.tree, 1, 999), None);
    }

    #[test]
    fn kinship_uses_common_ancestor_distances_and_always_level_c() {
        let fixture = fixture();
        let cases = [
            ((1, 2), "Parent"),
            ((2, 1), "Enfant"),
            ((1, 11), "Grand-parent"),
            ((11, 1), "Petit-enfant"),
            ((1, 7), "Frère/sœur"),
            ((1, 9), "Neveu/nièce"),
            ((9, 1), "Oncle/tante"),
            ((5, 9), "Cousinage au 1er degré"),
            ((5, 10), "Cousinage au 1er degré, éloignement 1"),
        ];
        for ((person, other), expected) in cases {
            let result = kinship(&fixture.tree, person, other);
            assert_eq!(result.label, expected, "{person} -> {other}");
            assert_eq!(result.kind, KinshipKind::Blood);
            assert_eq!(result.level, KinshipLevel::C);
        }
        assert_eq!(kinship(&fixture.tree, 1, 1).label, "Même personne");
    }

    #[test]
    fn kinship_falls_back_to_alliance_or_indirect() {
        let fixture = fixture();
        let alliance = kinship(&fixture.tree, 1, 4);
        assert_eq!(alliance.kind, KinshipKind::Alliance);
        assert_eq!(alliance.label, "Parenté par alliance");
        assert_eq!(alliance.level, KinshipLevel::C);

        let indirect = kinship(&fixture.tree, 1, 6);
        assert_eq!(indirect.kind, KinshipKind::Indirect);
        assert_eq!(indirect.label, "Parenté indirecte ou inconnue");
        assert_eq!(indirect.level, KinshipLevel::C);
        assert_eq!(kinship(&fixture.tree, 1, 999).kind, KinshipKind::Indirect);
    }

    #[test]
    fn exact_year_rejects_approximate_dates() {
        assert_eq!(exact_year("1840-05-12"), Some(1840));
        assert_eq!(exact_year("1840"), Some(1840));
        assert_eq!(exact_year("ABT 1840"), None);
        assert_eq!(exact_year("vers 1840"), None);
        assert_eq!(exact_year("BEF 1840"), None);
        assert_eq!(exact_year("BET 1840 AND 1845"), None);
    }

    #[test]
    fn trade_families_group_known_occupations() {
        let mut raw = BTreeMap::new();
        raw.insert("laboureur".to_string(), 4);
        raw.insert("menuisier".to_string(), 2);
        raw.insert("boulanger".to_string(), 1);
        raw.insert("inconnu total".to_string(), 1);
        let grouped = trade_families(&raw);
        assert!(grouped.contains(&("Agriculture", 4)));
        assert!(grouped.contains(&("Artisanat", 3)));
        assert!(grouped.contains(&("Autre", 1)));
    }

    #[test]
    fn summary_stats_masks_under_five_and_computes_mean_and_median() {
        let small = SummaryStats::from_values(vec![20, 30, 40, 50]);
        assert_eq!(small.count, 4);
        assert_eq!(small.mean_tenths, None);
        assert_eq!(small.median, None);
        assert_eq!((small.min, small.max), (20, 50));

        let big = SummaryStats::from_values(vec![70, 20, 50, 60, 40]);
        assert_eq!(big.count, 5);
        assert_eq!(big.mean_tenths, Some(480)); // 48.0
        assert_eq!(big.median, Some(50));
        assert_eq!((big.min, big.max), (20, 70));
    }

    #[test]
    fn exact_month_parses_iso_and_gedcom_and_rejects_approx() {
        assert_eq!(exact_month("1840-05-12"), Some(5));
        assert_eq!(exact_month("1840-12"), Some(12));
        assert_eq!(exact_month("15 JUL 1792"), Some(7));
        assert_eq!(exact_month("FEB 1800"), Some(2));
        assert_eq!(exact_month("1840"), None);
        assert_eq!(exact_month("ABT 15 JUL 1792"), None);
        assert_eq!(exact_month("BET JAN 1790 AND DEC 1792"), None);
    }

    #[test]
    fn primary_first_name_extracts_normalized_first_given_name() {
        let p = crate::model::Person {
            id: 1,
            gedcom_id: None,
            full_name: "Jean-Pierre Marie DUPONT".to_string(),
            given_names: Some("Jean-Pierre Marie".to_string()),
            surname: Some("DUPONT".to_string()),
            sex: Some("M".to_string()),
            notes: None,
        };
        assert_eq!(primary_first_name(&p).as_deref(), Some("jean-pierre"));
    }

    #[test]
    fn any_year_extracts_historical_years() {
        assert_eq!(any_year("ABT 1150"), Some(1150));
        assert_eq!(any_year("1792-07-15"), Some(1792));
        assert_eq!(any_year("15 JUL 1792"), Some(1792));
        assert_eq!(any_year("vers 1480"), Some(1480));
        assert_eq!(any_year("sans date"), None);
    }
}
