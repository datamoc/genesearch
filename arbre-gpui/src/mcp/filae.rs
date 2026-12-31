//! Outils MCP en lecture seule sur le connecteur Filae (phase 3a) :
//! état de synchronisation et personnes liées, lus **localement** dans la
//! base (table `parametres`). Aucun accès réseau à cette phase ; les outils
//! réseau (comparaison de fiches, envois) arrivent en phases 3b/3c.

use std::path::Path;

use anyhow::Result;
use rmcp::model::JsonObject;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use crate::connectors::{Site, load_path};
use crate::filae;
use crate::mcp::tools;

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

#[cfg(test)]
#[path = "filae_tests.rs"]
mod tests;
