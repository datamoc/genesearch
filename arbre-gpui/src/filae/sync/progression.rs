#![allow(dead_code)]

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use crate::{
    model::PersonId,
    services::{now_iso, today_iso, validate_database},
};

use super::PROGRESS_KEY;
use super::media::{open_readonly, param_value};

/// Dossier des documents téléchargés : `travail/sources/filae` à côté de la
/// base (partagé par la vue Filae et les jobs MCP).
pub fn documents_folder(database: &Path) -> PathBuf {
    database
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("travail")
        .join("sources")
        .join("filae")
}

// ---------------------------------------------------------------------------
// Fraîcheur (règle de Michel, 31/12/2026) : une personne dont la fiche a été
// comparée (resp. les documents synchronisés) il y a moins de 7 jours
// glissants n'est pas resynchronisée, sauf si l'option « forcer » est cochée.
// Deux horodatages indépendants par personne dans `parametres` :
// `filae.vue.<id>` (comparaison de fiche) et `filae.docs.<id>` (documents).
// Seules les exécutions RÉUSSIES sont horodatées : un échec sera retenté au
// lot suivant. En cas de doute (horodatage absent ou illisible), on
// resynchronise — la direction sûre.
// ---------------------------------------------------------------------------

/// Fenêtre de fraîcheur : 7 jours glissants, en secondes.
pub const FRAICHEUR_SECONDES: i64 = 7 * 24 * 60 * 60;

/// Préfixe des clés d'horodatage des comparisons de fiches.
pub const VUE_PREFIX: &str = "filae.vue.";
/// Préfixe des clés d'horodatage des passages de documents.
pub const DOCS_PREFIX: &str = "filae.docs.";

pub(crate) fn cle_horodatage(prefixe: &str, person: PersonId) -> String {
    format!("{prefixe}{person}")
}

/// Dernière exécution réussie d'une personne (secondes epoch), si connue.
pub(crate) fn dernier_fait(db_path: &Path, prefixe: &str, person: PersonId) -> Option<i64> {
    let connection = open_readonly(db_path).ok()?;
    let valeur = param_value(&connection, &cle_horodatage(prefixe, person)).ok()??;
    crate::services::epoch_from_iso(&valeur)
}

/// Vrai si la personne a été traitée avec succès il y a moins de 7 jours.
pub(crate) fn est_frais(db_path: &Path, prefixe: &str, person: PersonId, maintenant: i64) -> bool {
    match dernier_fait(db_path, prefixe, person) {
        Some(ts) if ts <= maintenant => maintenant - ts < FRAICHEUR_SECONDES,
        // Absent, illisible ou dans le futur (changement d'horloge) :
        // on resynchronise.
        _ => false,
    }
}

/// Filtre les liens dont la personne est fraîche pour ce préfixe.
/// Retourne (liens conservés, nombre de personnes écartées par fraîcheur).
pub(crate) fn filtrer_recents(
    db_path: &Path,
    liens: &std::collections::HashMap<PersonId, String>,
    prefixe: &str,
    force: bool,
) -> (std::collections::HashMap<PersonId, String>, usize) {
    if force {
        return (liens.clone(), 0);
    }
    let maintenant = crate::services::now_epoch();
    let mut gardes = std::collections::HashMap::new();
    let mut ecartes = 0;
    for (person, remote) in liens {
        if est_frais(db_path, prefixe, *person, maintenant) {
            ecartes += 1;
        } else {
            gardes.insert(*person, remote.clone());
        }
    }
    (gardes, ecartes)
}

/// Horodate une exécution réussie. Best effort, comme `save_progress` : une
/// écriture d'horodatage ne doit jamais interrompre un long lot — sa défaillance
/// ne coûte qu'une resynchronisation au lot suivant (direction sûre).
pub(crate) fn marquer_fait(db_path: &Path, prefixe: &str, person: PersonId) {
    let resultat: Result<()> = (|| {
        validate_database(db_path)?;
        let connection = Connection::open(db_path)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute(
            "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
             ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
            params![cle_horodatage(prefixe, person), now_iso()],
        )?;
        Ok(())
    })();
    let _ = resultat;
}

/// La progression persistée, si une synchro a été interrompue.
pub fn load_progress(db_path: &Path) -> Option<String> {
    let connection = open_readonly(db_path).ok()?;
    param_value(&connection, PROGRESS_KEY).ok()?
}

/// Persiste la progression courante (l'appelant ignore l'erreur : une écriture
/// de progression ne doit jamais interrompre un long lot).
pub fn save_progress(db_path: &Path, text: &str) -> Result<()> {
    validate_database(db_path)?;
    let connection = Connection::open(db_path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute(
        "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
         ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
        params![PROGRESS_KEY, text],
    )?;
    Ok(())
}

/// Efface la progression persistée (à la fin d'un lot réussi).
pub fn clear_progress(db_path: &Path) -> Result<()> {
    validate_database(db_path)?;
    let connection = Connection::open(db_path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute(
        "DELETE FROM parametres WHERE cle = ?1",
        params![PROGRESS_KEY],
    )?;
    Ok(())
}

/// Une ligne research_log autonome (hors transaction de stockage).
pub(crate) fn log_research(db_path: &Path, query: &str, result: &str) -> Result<()> {
    validate_database(db_path)?;
    let mut connection = Connection::open(db_path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    let tx = connection.transaction()?;
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'Filae', ?2, '', ?3, '')",
        params![today_iso(), query, result],
    )?;
    tx.commit()?;
    Ok(())
}
