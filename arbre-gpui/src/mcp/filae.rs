//! Outils MCP en lecture seule sur le connecteur Filae (phases 3a et 3b) :
//! état de synchronisation et personnes liées, lus **localement** dans la
//! base (table `parametres`), et comparaison d'une personne liée avec sa
//! fiche distante (réseau, session reprise du coffre Windows). Les outils
//! d'écriture arrivent en phase 3c.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use rmcp::model::JsonObject;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use crate::connectors::{Site, SyncStatus, load_path};
use crate::filae::{self, Client, Line, compare, read_sheet};
use crate::mcp::tools;
use crate::model::Tree;

/// État de la machine à états de synchronisation Filae
/// (`connecteur.filae.*` dans `parametres`) et texte de progression courant.
pub fn sync_state(db: &Path, _args: &Option<JsonObject>) -> Result<Value> {
    let etat = load_path(db, Site::Filae)?;
    let progression = filae::sync::load_progress(db);
    Ok(json!({
        "site": Site::Filae.label(),
        "statut": etat.status.as_str(),
        "dernier_debut": etat.last_started,
        "derniere_fin": etat.last_completed,
        "derniere_erreur": etat.last_error,
        "dernier_rapport": etat.last_report,
        "progression": progression,
    }))
}

/// Personnes liées à Filae (`filae.personne.<id>` → GUID distant), avec leur
/// nom local. Triées par identifiant local ; `limite` borne la liste.
pub fn linked_persons(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let limite = tools::limit_arg(args, "limite", 50)?;
    let liens = filae::load_links(db)?;
    let total = liens.len();
    let conn = tools::connect(db)?;
    let mut statement =
        conn.prepare("SELECT full_name FROM persons WHERE id = ?1")?;
    let mut ids: Vec<i64> = liens.keys().copied().collect();
    ids.sort_unstable();
    let mut personnes = Vec::new();
    for id in ids.iter().take(limite as usize) {
        let nom: Option<String> = statement.query_row([id], |row| row.get(0)).optional()?;
        personnes.push(json!({
            "personne_id": id,
            "nom": nom,
            "filae_guid": liens[id],
        }));
    }
    Ok(json!({
        "personnes": personnes,
        "total_liees": total,
        "limite": limite,
    }))
}

/// Compare une personne liée avec sa fiche Filae distante (phase 3b).
///
/// Garde-fous, dans l'ordre : refus si une synchronisation tourne dans
/// l'application (RUNNING/QUEUED), refus si la personne n'est pas liée,
/// refus si la session Filae est absente ou expirée. La session est reprise
/// du coffre Windows ; sans jeton, aucun accès réseau n'a lieu.
pub fn compare_person(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    compare_person_avec_client(db, args, &mut Client::new())
}

/// Variante avec client injecté (tests : coffre en mémoire, jamais de réseau).
fn compare_person_avec_client(
    db: &Path,
    args: &Option<JsonObject>,
    client: &mut Client,
) -> Result<Value> {
    let personne_id = tools::id_arg(args, "personne_id")?;
    let etat = load_path(db, Site::Filae)?;
    if matches!(etat.status, SyncStatus::Running | SyncStatus::Queued) {
        bail!(
            "synchronisation Filae en cours dans l'application (statut {}) — réessayez une fois terminée",
            etat.status.as_str()
        );
    }
    let liens = filae::load_links(db)?;
    let Some(guid) = liens.get(&personne_id) else {
        bail!("personne #{personne_id} non liée à Filae");
    };
    match client.resume() {
        Ok(true) => {}
        Ok(false) => {
            bail!("session Filae absente ou expirée : reconnectez-vous dans l'onglet Filae de l'application")
        }
        Err(erreur) => bail!("reprise de la session Filae impossible : {erreur}"),
    }
    let fiche = read_sheet(client, guid)
        .map_err(|erreur| anyhow!("lecture de la fiche Filae : {erreur}"))?;
    let tree = Tree::load(db).context("chargement de l'arbre local")?;
    let lignes = compare(&tree, personne_id, &fiche);
    let nom = tree.person(personne_id).map(|p| p.full_name.clone());
    let accords = lignes.iter().filter(|ligne| ligne.agrees()).count();
    Ok(json!({
        "personne_id": personne_id,
        "nom": nom,
        "filae_guid": guid,
        "fiche_distante": {
            "id": fiche.id,
            "nom": fiche.name,
            "evenements": fiche.events.len(),
            "relatifs": fiche.relatives.len(),
        },
        "accords": accords,
        "differences": lignes.len() - accords,
        "lignes": lignes.iter().map(ligne_json).collect::<Vec<_>>(),
    }))
}

/// Une ligne de comparaison (événement local, distant ou les deux).
fn ligne_json(ligne: &Line) -> Value {
    json!({
        "type": ligne.kind,
        "local": ligne.local.as_ref().map(|l| json!({
            "id": l.id,
            "date": l.date,
            "lieu": l.place,
        })),
        "distant": ligne.remote.as_ref().map(|r| json!({
            "date": r.date,
            "lieu": r.place,
            "event_id": r.event_id(),
        })),
        "accord": ligne.agrees(),
    })
}

#[cfg(test)]
#[path = "filae_tests.rs"]
mod tests;
