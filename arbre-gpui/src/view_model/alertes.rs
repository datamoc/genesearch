use std::collections::BTreeMap;

use crate::model::{PersonId, Tree, is_birth_kind, normalize};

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
pub(crate) fn alert_year(date: &str) -> Option<i32> {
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

