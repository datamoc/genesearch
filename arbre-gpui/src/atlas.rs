//! Static standalone HTML atlas & factual booklets export (S11).
//!
//! Produces a single self-contained HTML file that opens from disk without any
//! server or network request. Living people are strictly masked before output
//! and checked again with an independent second pass (same rules as S4).

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

use anyhow::{Result, bail};

use crate::{
    model::{PersonId, Tree},
    privacy::{NamePhrases, birth_cutoff, life_status},
    services,
};

const MASKED_LABEL: &str = "Vivant";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtlasReport {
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
    let phrases = NamePhrases::new(
        living
            .iter()
            .filter_map(|id| tree.person(*id))
            .map(|person| {
                (
                    person.full_name.as_str(),
                    person.given_names.as_deref(),
                    person.surname.as_deref(),
                )
            }),
    );
    let sanitize = |text: &str| {
        if phrases.found_in(text) {
            "[Texte masqué : personne probablement vivante]".to_string()
        } else {
            text.to_string()
        }
    };

    let mut published = Vec::new();
    let mut places: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
    for person in tree.people() {
        if living.contains(&person.id) {
            continue;
        }
        published.push(person);
        for event in tree.events(person.id) {
            if let Some(place) = event.place.as_deref() {
                let cleaned = place.trim();
                if !cleaned.is_empty() && !phrases.found_in(cleaned) {
                    places.entry(cleaned).or_default().insert(&person.full_name);
                }
            }
        }
    }

    let mut html = String::new();
    html.push_str("<!doctype html>\n<html lang=\"fr\">\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str(&format!("<title>{}</title>\n", escape_markup(title)));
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
    html.push_str(&format!("<h1>{}</h1>\n", escape_markup(title)));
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
            escape_markup(&person.full_name)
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
            escape_markup(&person.full_name),
            escape_markup(&dates)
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
                html.push_str(&format!("<li>{}</li>\n", escape_markup(&line)));
            }
            html.push_str("</ul>\n");
        }
        if let Some(notes) = person.notes.as_deref()
            && !notes.trim().is_empty()
        {
            html.push_str(&format!(
                "<p class=\"note\">{}</p>\n",
                escape_markup(&sanitize(notes))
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
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}</td></tr>\n",
                escape_markup(place),
                names.len()
            ));
        }
        html.push_str("</tbody></table>\n");
    }

    html.push_str("</body>\n</html>\n");

    // Independent second-pass leak verification on the serialized HTML (excluding published headings).
    if let Some(leaked) = phrases.find(&html) {
        bail!(
            "Export Atlas annulé : nom d’une personne probablement vivante détecté dans le fichier généré ({leaked})."
        );
    }

    services::write_atomically(out_path, &html)?;

    Ok(AtlasReport {
        persons_published: published.len(),
        persons_masked: living.len(),
        places_count: places.len(),
    })
}

/// People hidden from every shared file: no known death, and born less than
/// 111 years ago or at an unknown date.
pub fn probably_living(tree: &Tree) -> HashSet<PersonId> {
    detect_living(tree, birth_cutoff())
}

fn detect_living(tree: &Tree, cutoff: i32) -> HashSet<PersonId> {
    let mut living = HashSet::new();
    let mut undated = HashSet::new();
    let mut old = Vec::new();
    for person in tree.people() {
        let events = tree.events(person.id).iter();
        let status = life_status(
            person.notes.as_deref(),
            events.map(|event| (event.kind.as_str(), event.date.as_deref())),
            cutoff,
        );
        if status.birth_year.is_some_and(|year| year < cutoff) {
            old.push(person.id);
        }
        if status.maybe_living {
            living.insert(person.id);
            if status.birth_year.is_none() && !status.marked_private {
                undated.insert(person.id);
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

/// Escape a text for HTML or SVG.
pub fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::fs;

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
        assert_eq!(detect_living(&tree, 1915), HashSet::from([4, 5]));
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
