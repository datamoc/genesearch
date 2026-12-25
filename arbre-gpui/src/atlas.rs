//! Static standalone HTML atlas & factual booklets export (S11).
//!
//! Produces a single self-contained HTML file that opens from disk without any
//! server or network request. Living people are strictly masked before output
//! and checked again with an independent second pass (same rules as S4).

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::{
    model::{PersonId, Tree},
    services,
};

const LIVING_WINDOW_YEARS: i32 = 111;
const MASKED_LABEL: &str = "Vivant";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtlasReport {
    pub output_path: PathBuf,
    pub persons_total: usize,
    pub persons_published: usize,
    pub persons_masked: usize,
    pub places_count: usize,
}

/// Export a standalone, shareable HTML atlas with living people removed and
/// verified by an independent second pass against residual living names.
pub fn export_static_atlas_html(
    tree: &Tree,
    root_id: Option<PersonId>,
    title: &str,
    out_path: &Path,
) -> Result<AtlasReport> {
    let living = probably_living(tree);
    let phrases = living_phrases(tree, &living);
    let sanitize = |text: &str| {
        if mentions_living(&phrases, text) {
            "[Texte masqué : personne probablement vivante]".to_string()
        } else {
            text.to_string()
        }
    };

    let mut published = Vec::new();
    let mut places: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for person in tree.people() {
        if living.contains(&person.id) {
            continue;
        }
        published.push(person);
        for event in tree.events(person.id) {
            if let Some(place) = event.place.as_deref() {
                let cleaned = place.trim();
                if !cleaned.is_empty() && !mentions_living(&phrases, cleaned) {
                    places
                        .entry(cleaned.to_string())
                        .or_default()
                        .push(person.full_name.clone());
                }
            }
        }
    }

    let mut html = String::new();
    html.push_str("<!doctype html>\n<html lang=\"fr\">\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str(&format!("<title>{}</title>\n", escape_html(title)));
    html.push_str(
        "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
         <style>\n\
         body{background:#F6F1E6;color:#25221D;font-family:Georgia,serif;line-height:1.55;max-width:72ch;margin:2rem auto;padding:0 1rem}\n\
         h1,h2,h3{font-weight:400;border-bottom:1px solid rgba(37,34,29,.22);padding-bottom:.25rem}\n\
         .meta,.note{color:#5F574B;font-size:.9rem}\n\
         .side-a{color:#A63D2F}.side-b{color:#2B5A78}\n\
         article{margin:1.5rem 0;padding-bottom:1rem;border-bottom:1px solid rgba(37,34,29,.15)}\n\
         ul{padding-left:1.2rem}\n\
         table{border-collapse:collapse;width:100%;font-size:.9rem}\n\
         td,th{border-bottom:1px solid rgba(37,34,29,.15);padding:.3rem .4rem;text-align:left}\n\
         </style>\n</head>\n<body>\n",
    );
    html.push_str(&format!("<h1>{}</h1>\n", escape_html(title)));
    html.push_str(&format!(
        "<p class=\"meta\">{} personne(s) publiée(s) · {} personne(s) probablement vivante(s) masquée(s) ({MASKED_LABEL}) · {} lieu(x). Généré localement par arbre-gpui sans serveur.</p>\n",
        published.len(),
        living.len(),
        places.len()
    ));

    if let Some(root) = root_id
        && !living.contains(&root)
        && let Some(person) = tree.person(root)
    {
        html.push_str(&format!(
            "<p><strong>Point de départ :</strong> {}</p>\n",
            escape_html(&person.full_name)
        ));
    }

    // Booklet 1: factual entries per published person
    html.push_str("<h2>Livret des personnes</h2>\n");
    if published.is_empty() {
        html.push_str("<p class=\"meta\">Aucune personne publiable.</p>\n");
    }
    for person in &published {
        let (birth, death) = tree.life_dates(person.id);
        let dates = format!(
            "{} – {}",
            birth.as_deref().unwrap_or("non connu"),
            death.as_deref().unwrap_or("non connu")
        );
        html.push_str("<article>\n");
        html.push_str(&format!(
            "<h3>{} <span class=\"meta\">({})</span></h3>\n",
            escape_html(&person.full_name),
            escape_html(&dates)
        ));
        let events = tree.events(person.id);
        if !events.is_empty() {
            html.push_str("<ul>\n");
            for ev in events {
                let date = ev
                    .date
                    .as_deref()
                    .map(sanitize)
                    .unwrap_or_else(|| "non connu".to_string());
                let place = ev
                    .place
                    .as_deref()
                    .map(sanitize)
                    .unwrap_or_else(|| "non connu".to_string());
                let mut line = format!("{} — {} ({})", ev.kind, date, place);
                if let Some(details) = ev.details.as_deref()
                    && !details.trim().is_empty()
                {
                    line.push_str(&format!(" : {}", sanitize(details)));
                }
                let proofs = tree.event_evidence(ev.id);
                if !proofs.is_empty() {
                    let labels: Vec<String> = proofs
                        .iter()
                        .filter(|p| !p.is_refuted())
                        .map(|p| format!("[{}] {}", p.certainty, sanitize(&p.source_label)))
                        .collect();
                    if !labels.is_empty() {
                        line.push_str(&format!(" — Sources : {}", labels.join(" ; ")));
                    }
                }
                html.push_str(&format!("<li>{}</li>\n", escape_html(&line)));
            }
            html.push_str("</ul>\n");
        }
        if let Some(notes) = person.notes.as_deref()
            && !notes.trim().is_empty()
        {
            html.push_str(&format!(
                "<p class=\"note\">{}</p>\n",
                escape_html(&sanitize(notes))
            ));
        }
        html.push_str("</article>\n");
    }

    // Booklet 2: places index
    html.push_str("<h2>Livret des lieux</h2>\n");
    if places.is_empty() {
        html.push_str("<p class=\"meta\">Aucun lieu documenté.</p>\n");
    } else {
        html.push_str("<table><thead><tr><th>Lieu</th><th>Mentions</th></tr></thead><tbody>\n");
        for (place, names) in &places {
            let unique: BTreeSet<&str> = names.iter().map(String::as_str).collect();
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}</td></tr>\n",
                escape_html(place),
                unique.len()
            ));
        }
        html.push_str("</tbody></table>\n");
    }

    html.push_str("</body>\n</html>\n");

    // Independent second-pass leak verification on the serialized HTML (excluding published headings).
    if let Some(leaked) = find_html_leak(&html, &phrases) {
        bail!(
            "Export Atlas annulé : nom d’une personne probablement vivante détecté dans le fichier généré ({leaked})."
        );
    }

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
    }
    let temp = out_path.with_file_name(format!(
        "{}.tmp",
        out_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("atlas.html")
    ));
    fs::write(&temp, &html).with_context(|| format!("Impossible d’écrire {}", temp.display()))?;
    #[cfg(windows)]
    if out_path.exists() {
        let _ = fs::remove_file(out_path);
    }
    if let Err(err) = fs::rename(&temp, out_path) {
        let _ = fs::remove_file(&temp);
        return Err(err).with_context(|| format!("Impossible de remplacer {}", out_path.display()));
    }

    Ok(AtlasReport {
        output_path: out_path.to_path_buf(),
        persons_total: tree.len(),
        persons_published: published.len(),
        persons_masked: living.len(),
        places_count: places.len(),
    })
}

/// People hidden from every shared file: no known death, and born less than
/// 111 years ago or at an unknown date.
pub fn probably_living(tree: &Tree) -> HashSet<PersonId> {
    let year_now = services::today_iso()
        .split('-')
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(2026);
    detect_living(tree, year_now)
}

fn detect_living(tree: &Tree, year_now: i32) -> HashSet<PersonId> {
    let cutoff = year_now - LIVING_WINDOW_YEARS;
    let mut living = HashSet::new();
    let mut undated = HashSet::new();
    let mut old = Vec::new();
    for person in tree.people() {
        let events = tree.events(person.id);
        let has_death = events.iter().any(|ev| {
            matches!(
                ev.kind.as_str(),
                "décès" | "inhumation" | "succession" | "death" | "burial"
            )
        });
        let birth_year = events
            .iter()
            .filter(|ev| matches!(ev.kind.as_str(), "naissance" | "baptême" | "birth"))
            .filter_map(|ev| ev.date.as_deref().and_then(extract_year))
            .min();
        if birth_year.is_some_and(|year| year < cutoff) {
            old.push(person.id);
        }
        if has_death {
            continue;
        }
        let marked_private = person.notes.as_deref().is_some_and(|notes| {
            let folded = fold(notes);
            folded.contains("[prive") || folded.contains("#apriv")
        });
        if marked_private {
            living.insert(person.id);
            continue;
        }
        match birth_year {
            Some(year) if year < cutoff => {}
            year => {
                living.insert(person.id);
                if year.is_none() {
                    undated.insert(person.id);
                }
            }
        }
    }
    // An undated ancestor of someone born before the window is older still.
    let mut seen = HashSet::new();
    while let Some(person) = old.pop() {
        for parent in tree.parents(person) {
            if seen.insert(parent.person_id) {
                if undated.contains(&parent.person_id) {
                    living.remove(&parent.person_id);
                }
                old.push(parent.person_id);
            }
        }
    }
    living
}

fn living_phrases(tree: &Tree, living: &HashSet<PersonId>) -> Vec<String> {
    let mut set = BTreeSet::new();
    for &pid in living {
        let Some(person) = tree.person(pid) else {
            continue;
        };
        let full = flatten(&person.full_name);
        if full.contains(' ') {
            set.insert(full);
        }
        let given = flatten(person.given_names.as_deref().unwrap_or(""));
        let surname = flatten(person.surname.as_deref().unwrap_or(""));
        if !given.is_empty() && !surname.is_empty() {
            let first = given.split_whitespace().next().unwrap_or("");
            for g in [given.as_str(), first] {
                if !g.is_empty() {
                    set.insert(format!("{g} {surname}"));
                    set.insert(format!("{surname} {g}"));
                }
            }
        }
    }
    let mut phrases: Vec<String> = set.into_iter().collect();
    phrases.sort_by_key(|item| std::cmp::Reverse(item.len()));
    phrases
}

fn mentions_living(phrases: &[String], text: &str) -> bool {
    if phrases.is_empty() || text.is_empty() {
        return false;
    }
    let padded = format!(" {} ", flatten(text));
    phrases
        .iter()
        .any(|phrase| padded.contains(&format!(" {phrase} ")))
}

fn find_html_leak<'a>(html: &str, phrases: &'a [String]) -> Option<&'a str> {
    if phrases.is_empty() {
        return None;
    }
    let padded = format!(" {} ", flatten(html));
    phrases
        .iter()
        .find(|phrase| padded.contains(&format!(" {phrase} ")))
        .map(String::as_str)
}

fn fold(text: &str) -> String {
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

fn flatten(text: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for ch in fold(text).chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim_end().to_string()
}

fn extract_year(date: &str) -> Option<i32> {
    let bytes = date.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && let Ok(year) = date[i..i + 4].parse::<i32>()
            && (1000..=2100).contains(&year)
        {
            return Some(year);
        }
    }
    None
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn undated_ancestor_of_an_old_person_is_not_living() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(include_str!("../data/schema.sql"))
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO persons (id, full_name, notes) VALUES
                    (1, 'Enfant', NULL), (2, 'Parent', NULL), (3, 'Aïeul', NULL),
                    (4, 'Sans date', NULL), (5, 'Réservé', '[PRIVÉ]');
                 INSERT INTO relations (person_a, person_b, kind) VALUES
                    (2, 1, 'parent'), (3, 2, 'parent'), (5, 1, 'parent');
                 INSERT INTO events (person_id, kind, date) VALUES (1, 'naissance', '1700'), (1, 'décès', '1760');",
            )
            .unwrap();
        let tree = Tree::from_connection(&connection).unwrap();
        assert_eq!(detect_living(&tree, 2026), HashSet::from([4, 5]));
    }

    #[test]
    fn static_atlas_masks_living_people_and_notes() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-atlas-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let db = dir.join("base.db");
        let out = dir.join("atlas.html");
        services::create_database(&db, None).expect("create db");
        let conn = Connection::open(&db).expect("open db");
        conn.execute_batch(
            "INSERT INTO persons (id, full_name, given_names, surname, notes) VALUES
                (1, 'Henri DUPONT', 'Henri', 'DUPONT', 'Aïeul de Sophie Durand'),
                (2, 'Sophie DURAND', 'Sophie', 'DURAND', NULL);
             INSERT INTO events (id, person_id, kind, date, place) VALUES
                (1, 1, 'naissance', '1850-02-10', 'Tours'),
                (2, 1, 'décès', '1920-08-03', 'Tours'),
                (3, 2, 'naissance', '2001-04-05', 'Nantes');",
        )
        .expect("seed db");
        drop(conn);

        let tree = Tree::load(&db).expect("load tree");
        let report =
            export_static_atlas_html(&tree, Some(1), "Atlas de test", &out).expect("export");
        assert_eq!(report.persons_total, 2);
        assert_eq!(report.persons_published, 1);
        assert_eq!(report.persons_masked, 1);

        let html = fs::read_to_string(&out).expect("read html");
        assert!(html.contains("Henri DUPONT"));
        assert!(!html.contains("Sophie Durand"));
        assert!(!html.contains("Sophie DURAND"));
        assert!(html.contains("[Texte masqué"));
        assert!(html.contains("Tours"));
        assert!(!html.contains("Nantes"));

        let _ = fs::remove_dir_all(&dir);
    }
}
