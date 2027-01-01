//! Exécution sécurisée des outils MCP d'écriture (phase 2) : verrou « un seul
//! writer » (miroir du socle Python), sauvegarde horaire, transaction unique
//! et entrée `research_log`. La validation des paramètres et la préparation
//! des opérations sont dans `preparation.rs` ; l'approbation UI a lieu AVANT
//! `executer` (voir `server.rs`) : aucune écriture ni sauvegarde n'a lieu sans
//! décision explicite de l'utilisateur.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub use crate::mcp::preparation::preparer;
use crate::mcp::preparation::{AffirmationPreparee, EntreeJournal, LecturePreparee, Operation};
use crate::mcp::verrou::Verrou;
use crate::services;

/// Noms des outils d'écriture exposés (phase 2).
pub const OUTILS_ECRITURE: [&str; 3] = [
    "enregistrer_lecture",
    "ajouter_affirmation",
    "journaliser_recherche",
];

pub(crate) const LECTEUR_MCP: &str = "MCP (approuvé dans arbre-gpui)";

/// Une copie de toute la base au plus par heure, comme la rotation des
/// sauvegardes : entre deux copies, la transaction et `research_log` suffisent.
const INTERVALLE_SAUVEGARDE: Duration = Duration::from_secs(60 * 60);

/// Horodatage compact `AAAAMMJJ_HHMMSS` (même nommage que le socle Python).
fn horodatage() -> String {
    let maintenant = services::SimpleDateTime::now_utc();
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        maintenant.year,
        maintenant.month,
        maintenant.day,
        maintenant.hour,
        maintenant.minute,
        maintenant.second
    )
}

/// Copie MCP de cette base faite depuis moins de `INTERVALLE_SAUVEGARDE`.
/// Celles des scripts Python ne comptent pas : elles peuvent être en cours.
fn sauvegarde_recente(dossier: &Path, stem: &str) -> Option<PathBuf> {
    let prefixe = format!("{stem}_");
    std::fs::read_dir(dossier)
        .ok()?
        .flatten()
        .filter(|entree| {
            let nom = entree.file_name().to_string_lossy().into_owned();
            nom.strip_prefix(&prefixe)
                // Après `AAAAMMJJ_HHMMSS` : écarte une base au nom plus long.
                .and_then(|reste| reste.get(15..))
                .is_some_and(|reste| reste.starts_with("_avant-mcp-") && reste.ends_with(".db"))
        })
        .filter_map(|entree| Some((entree.metadata().ok()?.modified().ok()?, entree.path())))
        .filter(|(date, _)| date.elapsed().is_ok_and(|age| age < INTERVALLE_SAUVEGARDE))
        .max()
        .map(|(_, chemin)| chemin)
}

/// Dernière copie de la base si elle a moins d'une heure, sinon une nouvelle.
fn sauvegarde(db: &Path, outil: &str) -> Result<PathBuf> {
    sauvegarde_avec(db, outil, |source, destination| {
        services::backup_database(source, destination).map(|_| ())
    })
}

/// Variante du socle de sauvegarde pour une base SQLite sans schéma arbre-gpui.
/// La cadence et le nommage sont partagés avec les écritures de `arbre.db`.
pub(crate) fn sauvegarde_avec(
    db: &Path,
    outil: &str,
    copie: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<PathBuf> {
    let dossier = crate::database_folder(db).join("tmp");
    std::fs::create_dir_all(&dossier)
        .with_context(|| format!("création de {}", dossier.display()))?;
    let stem = db.file_stem().and_then(|s| s.to_str()).unwrap_or("arbre");
    if let Some(recente) = sauvegarde_recente(&dossier, stem) {
        return Ok(recente);
    }
    let destination = dossier.join(format!("{stem}_{}_avant-mcp-{outil}.db", horodatage()));
    copie(db, &destination).with_context(|| {
        format!(
            "sauvegarde avant écriture MCP dans {}",
            destination.display()
        )
    })?;
    Ok(destination)
}

/// Vérifie qu'une ligne existe, pour une erreur claire plutôt qu'un échec de
/// clé étrangère (et pour `claims`, dont le sujet n'en a pas).
pub(crate) fn verifier_existence(tx: &rusqlite::Transaction, table: &str, id: i64) -> Result<()> {
    let requete = match table {
        "persons" => "SELECT COUNT(*) FROM persons WHERE id = ?1",
        "events" => "SELECT COUNT(*) FROM events WHERE id = ?1",
        "relations" => "SELECT COUNT(*) FROM relations WHERE id = ?1",
        "sources" => "SELECT COUNT(*) FROM sources WHERE id = ?1",
        "readings" => "SELECT COUNT(*) FROM readings WHERE id = ?1",
        "places" => "SELECT COUNT(*) FROM places WHERE id = ?1",
        "stories" => "SELECT COUNT(*) FROM stories WHERE id = ?1",
        "story_people" => "SELECT COUNT(*) FROM story_people WHERE id = ?1",
        "story_places" => "SELECT COUNT(*) FROM story_places WHERE id = ?1",
        "person_places" => "SELECT COUNT(*) FROM person_places WHERE id = ?1",
        "chronicle_evidence" => "SELECT COUNT(*) FROM chronicle_evidence WHERE id = ?1",
        autre => bail!("table de référence inconnue : {autre}"),
    };
    let compte: i64 = tx.query_row(requete, params![id], |row| row.get(0))?;
    if compte == 0 {
        bail!("référence introuvable : {table} #{id}");
    }
    Ok(())
}

/// Exécute une opération préparée et approuvée : verrou, sauvegarde, puis
/// transaction unique avec entrée `research_log`. Retourne un JSON de résultat.
pub fn executer(db: &Path, operation: &Operation) -> Result<Value> {
    executer_en_transaction(db, operation.outil(), |tx| match operation {
        Operation::Lecture(lecture) => executer_lecture(tx, lecture),
        Operation::Affirmation(affirmation) => executer_affirmation(tx, affirmation),
        Operation::Journal(entree) => executer_journal(tx, entree),
    })
}

/// Socle commun de toutes les écritures MCP : verrou « un seul writer »,
/// sauvegarde horaire, transaction unique, entrée `research_log` (si le
/// travail rend un résumé) puis ajout du chemin de la sauvegarde au résultat.
pub(crate) fn executer_en_transaction(
    db: &Path,
    outil: &str,
    travail: impl FnOnce(&rusqlite::Transaction) -> Result<(Value, Option<String>)>,
) -> Result<Value> {
    let _verrou = Verrou::prendre(db)?;
    let sauvegarde = sauvegarde(db, outil)?;
    let mut conn = Connection::open(db)
        .with_context(|| format!("ouverture en écriture de {}", db.display()))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.transaction()?;
    let (mut resultat, journal) = travail(&tx)?;
    if let Some(resume) = journal {
        tx.execute(
            "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
             VALUES (?1, 'arbre-gpui', ?2, '', ?3, '')",
            params![
                services::today_iso(),
                format!("Écriture MCP {outil} (approuvée dans l'UI)"),
                resume,
            ],
        )
        .context("écriture de research_log")?;
    }
    tx.commit().context("validation de la transaction MCP")?;
    // Le chemin de la sauvegarde est retourné au client pour traçabilité.
    if let Value::Object(ref mut objet) = resultat {
        objet.insert(
            "sauvegarde".into(),
            Value::String(sauvegarde.display().to_string()),
        );
    }
    Ok(resultat)
}

fn executer_lecture(
    tx: &rusqlite::Transaction,
    lecture: &LecturePreparee,
) -> Result<(Value, Option<String>)> {
    let source_id = match (&lecture.source_id, &lecture.nouvelle_source) {
        (Some(id), None) => {
            verifier_existence(tx, "sources", *id)?;
            *id
        }
        (None, Some(nouvelle)) => {
            tx.execute(
                "INSERT INTO sources (label, url, reference, consulted, published)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![
                    nouvelle.label,
                    nouvelle.url,
                    nouvelle.reference,
                    services::today_iso()
                ],
            )
            .context("création de la source")?;
            tx.last_insert_rowid()
        }
        _ => bail!("exactement une source requise (déjà validé)"),
    };
    tx.execute(
        "INSERT INTO readings (source_id, locator_type, locator_value, transcription, observation, reader)
         VALUES (?1, 'vue', ?2, ?3, ?4, ?5)",
        params![
            source_id,
            lecture.locator_valeur,
            lecture.transcription,
            lecture.observation,
            LECTEUR_MCP
        ],
    )
    .context("création de la lecture")?;
    let lecture_id = tx.last_insert_rowid();
    for personne in &lecture.personnes {
        verifier_existence(tx, "persons", *personne)?;
        tx.execute(
            "INSERT INTO reading_targets (reading_id, target_key, person_id, field_name)
             VALUES (?1, ?2, ?3, '')",
            params![lecture_id, format!("person:{personne}"), personne],
        )
        .with_context(|| format!("liaison de la personne {personne}"))?;
    }
    for evenement in &lecture.evenements {
        verifier_existence(tx, "events", *evenement)?;
        tx.execute(
            "INSERT INTO reading_targets (reading_id, target_key, event_id, field_name)
             VALUES (?1, ?2, ?3, '')",
            params![lecture_id, format!("event:{evenement}"), evenement],
        )
        .with_context(|| format!("liaison de l'événement {evenement}"))?;
    }
    let cibles = lecture.personnes.len() + lecture.evenements.len();
    Ok((
        json!({ "lecture_id": lecture_id, "source_id": source_id, "cibles": cibles }),
        Some(format!(
            "Lecture #{lecture_id} (source {source_id}, vue {}) — {cibles} cible(s) liée(s)",
            lecture.locator_valeur
        )),
    ))
}

fn executer_affirmation(
    tx: &rusqlite::Transaction,
    affirmation: &AffirmationPreparee,
) -> Result<(Value, Option<String>)> {
    let table_sujet = match affirmation.sujet_type.as_str() {
        "person" => "persons",
        "event" => "events",
        "relation" => "relations",
        _ => bail!("sujet_type invalide (déjà validé)"),
    };
    verifier_existence(tx, table_sujet, affirmation.sujet_id)?;
    if let Some(lecture_id) = affirmation.lecture_id {
        verifier_existence(tx, "readings", lecture_id)?;
    }
    tx.execute(
        "INSERT INTO claims (subject_type, subject_id, proposition, status, certainty, created_by, notes)
         VALUES (?1, ?2, ?3, 'proposed', ?4, ?5, ?6)",
        params![
            affirmation.sujet_type,
            affirmation.sujet_id,
            affirmation.proposition,
            affirmation.certitude,
            LECTEUR_MCP,
            affirmation.notes
        ],
    )
    .context("création de l'affirmation")?;
    let claim_id = tx.last_insert_rowid();
    if let Some(lecture_id) = affirmation.lecture_id {
        tx.execute(
            "INSERT INTO claim_readings (claim_id, reading_id, stance, note)
             VALUES (?1, ?2, 'supports', 'liée via MCP approuvé')",
            params![claim_id, lecture_id],
        )
        .with_context(|| format!("liaison à la lecture {lecture_id}"))?;
    }
    Ok((
        json!({ "affirmation_id": claim_id, "lecture_id": affirmation.lecture_id }),
        Some(format!(
            "Affirmation #{claim_id} ({} #{}, certitude {})",
            affirmation.sujet_type, affirmation.sujet_id, affirmation.certitude
        )),
    ))
}

fn executer_journal(
    tx: &rusqlite::Transaction,
    entree: &EntreeJournal,
) -> Result<(Value, Option<String>)> {
    // L'entrée research_log EST l'écriture : pas de double journalisation.
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'arbre-gpui', ?2, '', ?3, ?4)",
        params![
            services::today_iso(),
            entree.requete,
            entree.resultat,
            entree.prochaine_etape
        ],
    )
    .context("écriture de research_log")?;
    Ok((json!({ "entree_id": tx.last_insert_rowid() }), None))
}

#[cfg(test)]
#[path = "ecriture_tests.rs"]
mod tests;
