//! Opérations unitaires des jobs Filae (phase 3c, décisions de Michel du
//! 31/12/2026) : envoi d'un événement avec son document, marquage inSource
//! d'un média déjà présent chez Filae. Appelées par le worker de
//! `filae_jobs` après les garde-fous (synchro UI, session) ; elles
//! réutilisent les fonctions de `filae::sync`, qui appliquent la porte vie
//! privée, l'unicité et l'audit `research_log` (droit permanent + audit,
//! pas de modale par envoi).

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};

use crate::filae::sync::{self, send_event_and_document};
use crate::filae::{Client, compare, load_links, may_be_sent, read_sheet};
use crate::mcp::fichier_preuve;
use crate::model::Tree;

/// Envoie la valeur d'un événement local PUIS son document à Filae, via
/// `send_event_and_document` existant (porte vie privée, unicité
/// `filae_has_image`, cadence 10 s, research_log). Retourne un message
/// de résultat lisible pour le job.
pub fn envoyer_evenement_document(
    db_path: &Path,
    client: &mut Client,
    personne_id: i64,
    evenement_id: i64,
    fichier: &str,
) -> Result<String> {
    // Revérifié ici : le fichier a pu changer pendant l'attente en file.
    let chemin = fichier_preuve::resoudre(db_path, fichier)?;
    let liens = load_links(db_path)?;
    let Some(remote_id) = liens.get(&personne_id) else {
        bail!("personne #{personne_id} non liée à Filae");
    };
    let tree = Tree::load(db_path).context("chargement de l'arbre local")?;
    ensure!(
        may_be_sent(&tree, personne_id),
        "personne #{personne_id} : elle ne doit pas quitter la base (porte vie privée)"
    );
    let fiche = read_sheet(client, remote_id)
        .map_err(|erreur| anyhow!("lecture de la fiche Filae : {erreur}"))?;
    let lignes = compare(&tree, personne_id, &fiche);
    let Some(ligne) = lignes
        .iter()
        .find(|l| l.local.as_ref().map(|local| local.id) == Some(evenement_id))
    else {
        bail!(
            "événement local #{evenement_id} introuvable dans la comparaison de la personne #{personne_id} (vérifiez personne_id et evenement_id)"
        );
    };
    let reponse = send_event_and_document(
        client,
        db_path,
        &tree,
        personne_id,
        remote_id,
        ligne,
        &chemin,
    )?;
    let input_id = reponse["items"][0]["inputId"].as_str().unwrap_or("?");
    let nom_fichier = chemin
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| fichier.to_string());
    Ok(format!(
        "événement « {} » (local #{evenement_id}) et document « {nom_fichier} » envoyés à Filae (inputId {input_id}) — tracé dans research_log",
        ligne.kind
    ))
}

/// Marque un média DÉJÀ présent chez Filae comme source (inSource) avec un
/// titre lisible, via `sync::marquer_source` (porte vie privée, vérification
/// d'appartenance du média, conservation des liaisons et de la description,
/// research_log). Retourne le message de résultat lisible pour le job.
pub fn marquer_source(
    db_path: &Path,
    client: &mut Client,
    personne_id: i64,
    media_guid: &str,
    titre: &str,
    evenement_id: Option<i64>,
) -> Result<String> {
    let liens = load_links(db_path)?;
    let Some(remote_id) = liens.get(&personne_id) else {
        bail!("personne #{personne_id} non liée à Filae");
    };
    let tree = Tree::load(db_path).context("chargement de l'arbre local")?;
    sync::marquer_source(
        client,
        db_path,
        &tree,
        personne_id,
        remote_id,
        media_guid,
        titre,
        evenement_id,
    )
}
