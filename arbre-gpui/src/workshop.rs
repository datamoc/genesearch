//! Quality-control workshop model (spec S8) and life-span estimation (S10.1).
//!
//! Collects ambiguous/missing places, conservative duplicate candidates (never
//! proposing a merge when two exact dates conflict), and graphic-only life
//! span estimates (`sure = false`, never displayed as dates).

#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::{
    geo::{GeoData, GeoMatch},
    model::{PersonId, Tree},
    view_model::{coherence_alerts, extract_year, raw_place_counts},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateCandidate {
    pub left: PersonId,
    pub right: PersonId,
    pub matching_signals: Vec<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkshopSummary {
    pub ambiguous_places: Vec<(String, usize)>,
    pub unlocated_places: Vec<(String, usize)>,
    pub duplicate_candidates: Vec<DuplicateCandidate>,
    pub coherence_alert_count: usize,
}

impl WorkshopSummary {
    pub fn build(tree: &Tree, geo: &GeoData) -> Self {
        let mut ambiguous_places = Vec::new();
        let mut unlocated_places = Vec::new();
        for (place, count) in raw_place_counts(tree) {
            match geo.locate(&place) {
                GeoMatch::Ambiguous { .. } => ambiguous_places.push((place, count)),
                GeoMatch::NotFound { .. } => unlocated_places.push((place, count)),
                GeoMatch::Exact { .. } | GeoMatch::Approximate { .. } => {}
            }
        }
        Self {
            ambiguous_places,
            unlocated_places,
            duplicate_candidates: find_duplicate_candidates(tree),
            coherence_alert_count: coherence_alerts(tree).len(),
        }
    }
}

/// Suggest potential duplicates ONLY when at least two independent elements
/// agree beyond the name, and NEVER when two exact birth or death dates conflict.
pub fn find_duplicate_candidates(tree: &Tree) -> Vec<DuplicateCandidate> {
    let mut by_name: BTreeMap<String, Vec<PersonId>> = BTreeMap::new();
    for person in tree.people() {
        let key = norm(&person.full_name);
        if !key.is_empty() && key != "(sans nom)" {
            by_name.entry(key).or_default().push(person.id);
        }
    }

    let mut candidates = Vec::new();
    for ids in by_name.into_values() {
        if ids.len() < 2 {
            continue;
        }
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let (a, b) = (ids[i], ids[j]);
                let (ab, ad) = exact_life_years(tree, a);
                let (bb, bd) = exact_life_years(tree, b);
                // Hard rule (method.md): two exact dates that disagree forbid a merge.
                if let (Some(x), Some(y)) = (ab, bb)
                    && x != y
                {
                    continue;
                }
                if let (Some(x), Some(y)) = (ad, bd)
                    && x != y
                {
                    continue;
                }
                let mut signals = Vec::new();
                if let (Some(x), Some(y)) = (ab, bb)
                    && x == y
                {
                    signals.push("année de naissance identique");
                }
                if let (Some(x), Some(y)) = (ad, bd)
                    && x == y
                {
                    signals.push("année de décès identique");
                }
                if shares_place(tree, a, b) {
                    signals.push("lieu commun");
                }
                if shares_parent(tree, a, b) {
                    signals.push("parent commun");
                }
                if signals.len() >= 2 {
                    candidates.push(DuplicateCandidate {
                        left: a,
                        right: b,
                        matching_signals: signals,
                    });
                }
            }
        }
    }
    candidates
}

/// Graphic-only life span (`sure = false` when estimated from marriage, first
/// child or parent dates per `storigin/prompts/guides/method.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifeSpan {
    pub start: i32,
    pub end: i32,
    pub sure: bool,
}

pub fn estimate_life_span(tree: &Tree, id: PersonId, is_female: bool) -> Option<LifeSpan> {
    let (birth, death) = exact_life_years(tree, id);
    if let (Some(b), Some(d)) = (birth, death)
        && d >= b
    {
        return Some(LifeSpan {
            start: b,
            end: d,
            sure: true,
        });
    }
    if let Some(b) = birth {
        return Some(LifeSpan {
            start: b,
            end: b + 70,
            sure: false,
        });
    }
    // Estimate birth from marriage (-27 M / -24 F), else first child (-32 / -28), else parents + 30.
    let marriage_year = tree
        .events(id)
        .iter()
        .filter(|e| e.kind == "mariage")
        .filter_map(|e| e.date.as_deref().and_then(extract_year))
        .min();
    if let Some(m) = marriage_year {
        let est = m - if is_female { 24 } else { 27 };
        return Some(LifeSpan {
            start: est,
            end: death.unwrap_or(est + 70),
            sure: false,
        });
    }
    let first_child_birth = tree
        .children(id)
        .into_iter()
        .filter_map(|rel| exact_life_years(tree, rel.person_id).0)
        .min();
    if let Some(c) = first_child_birth {
        let est = c - if is_female { 28 } else { 32 };
        return Some(LifeSpan {
            start: est,
            end: death.unwrap_or(est + 70),
            sure: false,
        });
    }
    let parent_birth = tree
        .parents(id)
        .into_iter()
        .filter_map(|rel| exact_life_years(tree, rel.person_id).0)
        .min();
    if let Some(p) = parent_birth {
        let est = p + 30;
        return Some(LifeSpan {
            start: est,
            end: death.unwrap_or(est + 70),
            sure: false,
        });
    }
    None
}

fn exact_life_years(tree: &Tree, id: PersonId) -> (Option<i32>, Option<i32>) {
    let (birth, death) = tree.life_dates(id);
    let parse = |raw: Option<String>| {
        let first = raw.as_deref()?.split(" | ").next()?.trim();
        let word = first
            .split(|c: char| c.is_whitespace() || c == '.')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        if matches!(
            word.as_str(),
            "abt"
                | "est"
                | "cal"
                | "bet"
                | "from"
                | "to"
                | "bef"
                | "aft"
                | "vers"
                | "v"
                | "env"
                | "environ"
                | "ca"
                | "circa"
                | "entre"
                | "avant"
                | "av"
                | "après"
                | "apres"
                | "ap"
        ) {
            return None;
        }
        extract_year(first)
    };
    (parse(birth), parse(death))
}

fn shares_place(tree: &Tree, a: PersonId, b: PersonId) -> bool {
    let places = |id: PersonId| -> HashSet<String> {
        tree.events(id)
            .iter()
            .filter_map(|e| e.place.as_deref())
            .map(norm)
            .filter(|s| !s.is_empty())
            .collect()
    };
    let pa = places(a);
    let pb = places(b);
    !pa.is_disjoint(&pb)
}

fn shares_parent(tree: &Tree, a: PersonId, b: PersonId) -> bool {
    let parents = |id: PersonId| -> HashSet<PersonId> {
        tree.parents(id).into_iter().map(|r| r.person_id).collect()
    };
    !parents(a).is_disjoint(&parents(b))
}

fn norm(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services;
    use rusqlite::Connection;
    use std::fs;

    #[test]
    fn duplicate_detection_forbids_conflicting_exact_dates() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-workshop-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let db = dir.join("base.db");
        services::create_database(&db, None).expect("create db");
        let conn = Connection::open(&db).expect("open db");
        conn.execute_batch(
            "INSERT INTO persons (id, full_name) VALUES
                (1, 'Jean MARTIN'),
                (2, 'Jean MARTIN'),
                (3, 'Marie DURAND'),
                (4, 'Marie DURAND');
             INSERT INTO events (id, person_id, kind, date, place) VALUES
                (1, 1, 'naissance', '1840-01-01', 'Lyon'),
                (2, 2, 'naissance', '1842-01-01', 'Lyon'),
                (3, 3, 'naissance', '1850-05-05', 'Tours'),
                (4, 4, 'naissance', '1850-05-05', 'Tours');",
        )
        .expect("seed db");
        drop(conn);

        let tree = Tree::load(&db).expect("load tree");
        let candidates = find_duplicate_candidates(&tree);
        assert_eq!(candidates.len(), 1);
        assert_eq!((candidates[0].left, candidates[0].right), (3, 4));
        assert!(candidates[0].matching_signals.len() >= 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn life_span_estimation_marks_estimates_as_not_sure() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-lifespan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let db = dir.join("base.db");
        services::create_database(&db, None).expect("create db");
        let conn = Connection::open(&db).expect("open db");
        conn.execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (1, 'Pierre LEFEVRE');
             INSERT INTO events (id, person_id, kind, date) VALUES (1, 1, 'mariage', '1860-06-12');",
        )
        .expect("seed db");
        drop(conn);

        let tree = Tree::load(&db).expect("load tree");
        let span = estimate_life_span(&tree, 1, false).expect("estimate");
        assert!(!span.sure);
        assert_eq!(span.start, 1833);
        let _ = fs::remove_dir_all(&dir);
    }
}
