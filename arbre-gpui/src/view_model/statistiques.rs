use std::collections::BTreeMap;

use crate::model::{PersonId, Tree, exact_year, first_date, normalize};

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
    pub(crate) fn from_values(mut values: Vec<i32>) -> Self {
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
pub(crate) fn exact_month(text: &str) -> Option<usize> {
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
pub(crate) fn primary_first_name(person: &crate::model::Person) -> Option<String> {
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

pub(crate) fn trade_families(professions: &BTreeMap<String, usize>) -> Vec<(&'static str, usize)> {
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
pub(crate) fn any_year(text: &str) -> Option<i32> {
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

