//! Batch sync of the online tree and its documents (phase 2b of the
//! connectors plan), driven later by the window on the job board (phase 4).
//!
//! Two jobs:
//! - `sync_tree` reads every linked person's sheet and compares it with the
//!   local base — a report only, copies stay one click at a time — and moves
//!   the site's sync state machine (IDLE → QUEUED → RUNNING → SUCCESS/FAILED).
//! - `sync_documents` lists the documents attached to each linked person and
//!   downloads the images one every `DOCUMENT_PACE` (10 s, the pace the user
//!   confirmed on 2026-12-31), storing them on disk and in the `media` tables,
//!   with one `research_log` line each. Documents already synced are skipped.
//!
//! Privacy: the same gate as the rest of the connector — nobody born after
//! 1900 without a level-A proven death in the base, and nobody probably
//! alive, is read or downloaded (rule updated on 2026-12-31,
//! scripts/filae-api.md §1).
//!
//! Full resolution: acts are downloaded through the viewer chain identified
//! on 2026-12-31 (scripts/filae-api.md §3.3) — `ViewerDetails` gives the
//! act's page, `documentPageDetails` the IIP image path, and the IIP export
//! (`/iipsrv?FIF={image}&CVT=jpeg`) the JPEG in one request.
//!
//! Image unicity, both directions (the user's rule of 2026-12-31,
//! scripts/filae-api.md §1) :
//! - download: an image already in the base is never downloaded nor stored
//!   twice — checked by media (`filae.media.<guid>`), then by page/act
//!   identity (`filae.page.<pageId>` / `filae.acte.<acteId>`, recorded at each
//!   store, checked after metadata resolution and BEFORE any image transfer),
//!   then by content (`media.sha256`) as a safety net;
//! - upload: no image is ever sent to Filae without first calling
//!   `filae_has_image` — Filae must not receive an image it already has.
//!   Sending exists: `send_document` (privacy gate, unicity, paced upload,
//!   research_log) and `send_event_and_document` (event value then its
//!   document, scripts/filae-api.md §3.4).

// Wired into the Filae view with the batch job (phase 4).
#![allow(dead_code)]

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use sha2::{Digest, Sha256};

use crate::{
    connectors::{Site, SyncStatus, load_path, save_path},
    model::{PersonId, Tree},
    services::now_iso,
};

use super::{
    BatchReport, Client, Failure, SyncProgress, compare_linked, load_links, may_be_sent, read_sheet,
};

/// One document attached to a person of the online tree, as captured from a
/// real `tree/media/by-person` response on 2026-12-31 (scripts/filae-api.md §4.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// `mediaGuid`: what a previous run synced is skipped, under the
    /// `filae.media.<remote_id>` parameter.
    pub remote_id: String,
    /// `title` (« Décès »), or `description» (« Etat civil - Archives de la
    /// Moselle ») when the title is empty.
    pub title: String,
    /// `mediaUrl` as the site gives it — a 90×90 vignette for an act; used as
    /// a fallback when the full-resolution chain does not apply.
    pub image_url: Option<String>,
    /// `fileName`: the relative path `/{documentGuid}/{xx}/{yy}/{pageGuid}.jpg`.
    pub path: Option<String>,
    /// `linkedPersonGuid`, `acteId`, `baseTypeId`: the parameters of the
    /// full-resolution chain (scripts/filae-api.md §3.3). Absent on a
    /// « Releve » index record, which carries no image.
    pub linked_person_guid: Option<String>,
    pub act_id: Option<String>,
    pub base_type_id: Option<i64>,
}

/// The report of a document sync.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Linked persons whose documents were listed.
    pub persons: usize,
    /// Persons the privacy gate keeps home.
    pub skipped: usize,
    /// Persons skipped by the 7-day freshness window (règle du 31/12/2026).
    pub recents: usize,
    pub downloaded: usize,
    /// Images déjà présentes dans la base (même média, même page/acte ou même
    /// contenu) — jamais retéléchargées ni stockées en double.
    pub already: usize,
    /// Items that carry no image (a « Releve » index record, for instance).
    pub sans_image: usize,
    pub failed: usize,
}

/// Compares every linked person with their sheet and records the run in the
/// site's sync state. A session that Filae stops (warning, captcha, refusal)
/// ends the run as FAILED; per-person read failures are reported, not fatal.
/// `progress` is called at the start of each person.
pub fn sync_tree(
    client: &mut Client,
    db_path: &Path,
    progress: &mut dyn FnMut(&SyncProgress),
    force: bool,
) -> Result<BatchReport> {
    let tree = Tree::load(db_path)?;
    let links = load_links(db_path)?;
    // Fraîcheur : les personnes comparées il y a moins de 7 jours sont
    // écartées, sauf option « forcer ».
    let (links, recents) = filtrer_recents(db_path, &links, VUE_PREFIX, force);
    let mut session = load_path(db_path, Site::Filae)?;
    // A previous run may have been interrupted: back to idle first.
    if matches!(session.status, SyncStatus::Queued | SyncStatus::Running) {
        session.move_to(SyncStatus::Idle)?;
    }
    session.move_to(SyncStatus::Queued)?;
    session.last_started = Some(now_iso());
    session.last_error = None;
    session.move_to(SyncStatus::Running)?;
    save_path(&session, db_path)?;

    let mut stopped: Option<String> = None;
    let mut report = compare_linked(
        &tree,
        &links,
        |id| {
            if stopped.is_some() {
                // The session is dead: fail fast without touching the network.
                return Err(Failure::SignedOut);
            }
            match read_sheet(client, id) {
                Ok(sheet) => Ok(sheet),
                Err(failure) => {
                    if matches!(
                        failure,
                        Failure::Stopped(_) | Failure::SignedOut | Failure::Control(_)
                    ) {
                        stopped = Some(failure.to_string());
                    }
                    Err(failure)
                }
            }
        },
        progress,
    );
    report.recents = recents;
    // Horodatage des fiches lues avec succès — y compris si la session
    // s'est arrêtée ensuite : les personnes non lues seront reprises au
    // prochain lot (elles n'ont pas d'horodatage).
    for entry in &report.entries {
        if entry.error.is_none() {
            marquer_fait(db_path, VUE_PREFIX, entry.person);
        }
    }

    match stopped {
        Some(message) => {
            session.move_to(SyncStatus::Failed)?;
            session.last_error = Some(message.clone());
            session.last_completed = Some(now_iso());
            save_path(&session, db_path)?;
            Err(anyhow!(message))
        }
        None => {
            session.move_to(SyncStatus::Success)?;
            session.last_completed = Some(now_iso());
            session.last_report = Some(format!(
                "{} fiches lues, {} en échec, {} différentes, {} écartées (vie privée), {} récentes ignorées (7 jours)",
                report.read(),
                report.failed(),
                report.differing(),
                report.skipped,
                report.recents
            ));
            save_path(&session, db_path)?;
            Ok(report)
        }
    }
}

/// Downloads the documents attached to every linked person, one image every
/// `DOCUMENT_PACE`. Each image is written under `folder`, recorded in
/// `sources`/`media`/`media_people` and journaled in `research_log`; a
/// document whose `filae.media.<remote_id>` parameter exists is skipped.
/// `progress` is called at the start of each person and after each document.
/// The sync state machine is left to `sync_tree` (one state per site).
pub fn sync_documents(
    client: &mut Client,
    db_path: &Path,
    folder: &Path,
    progress: &mut dyn FnMut(&SyncProgress),
    force: bool,
) -> Result<SyncReport> {
    let tree = Tree::load(db_path)?;
    let links = load_links(db_path)?;
    // Fraîcheur : les personnes dont les documents ont été synchronisés il y
    // a moins de 7 jours sont écartées, sauf option « forcer ».
    let (links, recents) = filtrer_recents(db_path, &links, DOCS_PREFIX, force);
    std::fs::create_dir_all(folder)
        .with_context(|| format!("Impossible de créer {}", folder.display()))?;
    let mut report = SyncReport {
        recents,
        ..SyncReport::default()
    };
    let mut linked: Vec<(PersonId, String)> = links
        .iter()
        .map(|(person, id)| (*person, id.clone()))
        .collect();
    linked.sort_by_key(|(person, _)| *person);
    let total = linked.len();
    for (index, (person, remote_id)) in linked.into_iter().enumerate() {
        let local = tree.person(person);
        let name = local
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| remote_id.clone());
        progress(&SyncProgress {
            person_index: index + 1,
            persons_total: total,
            documents_done: report.downloaded,
            current: name,
        });
        let Some(local) = local else {
            report.failed += 1;
            continue;
        };
        if !may_be_sent(&tree, person) {
            report.skipped += 1;
            continue;
        }
        let items =
            list_media(client, &remote_id).map_err(|failure| anyhow!(failure.to_string()))?;
        report.persons += 1;
        for item in &items {
            let current: String;
            'document: {
                let Some(document) = document_of(item) else {
                    report.failed += 1;
                    current = "document illisible".to_string();
                    break 'document;
                };
                current = document.title.clone();
                if synced_media_id(db_path, &document.remote_id)?.is_some() {
                    report.already += 1;
                    break 'document;
                }
                // Full resolution through the viewer chain when the media is an
                // act ; otherwise the URL the site gives ; otherwise no image.
                // The transfer itself is paced by get_bytes/get_act_image.
                // A stopped session aborts the run ; any other per-document
                // error is counted and the run goes on.
                let resolved = match resolve_iip_image(client, &document) {
                    Ok(resolved) => resolved,
                    Err(failure) if is_fatal(&failure) => {
                        return Err(anyhow!(failure.to_string()));
                    }
                    Err(_) => {
                        report.failed += 1;
                        break 'document;
                    }
                };
                // Unicité, couche 2 : page ou acte déjà connu — ne pas télécharger.
                if let Some(resolved) = &resolved
                    && identity_known(db_path, &document, resolved)?
                {
                    report.already += 1;
                    break 'document;
                }
                let transferred = match &resolved {
                    Some(resolved) => client.get_act_image(&resolved.image),
                    None => match &document.image_url {
                        Some(url) => client.get_bytes(url),
                        None => {
                            // No image at all (a « Releve » index record).
                            report.sans_image += 1;
                            break 'document;
                        }
                    },
                };
                let bytes = match transferred {
                    Ok(bytes) => bytes,
                    Err(failure) if is_fatal(&failure) => {
                        return Err(anyhow!(failure.to_string()));
                    }
                    Err(_) => {
                        report.failed += 1;
                        break 'document;
                    }
                };
                // Unicité, couche 3 : contenu déjà en base — ne pas stocker de
                // doublon (le transfert a eu lieu : voir la limite documentée).
                let sha256 = hex(&Sha256::digest(&bytes));
                if content_known(db_path, &sha256)? {
                    report.already += 1;
                    break 'document;
                }
                store_document(
                    db_path,
                    folder,
                    person,
                    &local.full_name,
                    &document,
                    &bytes,
                    &sha256,
                    resolved.as_ref(),
                )?;
                report.downloaded += 1;
            }
            progress(&SyncProgress {
                person_index: index + 1,
                persons_total: total,
                documents_done: report.downloaded,
                current,
            });
        }
        // Le passage documents de cette personne est terminé (la liste a été
        // lue avec succès) : on l'horodate pour la fenêtre de 7 jours.
        marquer_fait(db_path, DOCS_PREFIX, person);
    }
    Ok(report)
}

/// Clé `parametres` où la progression courante est persistée : elle survit à
/// un redémarrage de l'application, et une synchro interrompue se voit ainsi.
pub const PROGRESS_KEY: &str = "connecteur.filae.progress";

mod envoi;
mod media;
mod progression;

use envoi::{document_of, hex, list_media, store_document};
use media::{content_known, identity_known, is_fatal, resolve_iip_image, synced_media_id};
use progression::{filtrer_recents, marquer_fait};

pub use envoi::send_document;
pub use media::{marquer_source, send_event_and_document};
pub use progression::{
    DOCS_PREFIX, VUE_PREFIX, clear_progress, documents_folder, load_progress, save_progress,
};

// Ré-exports réservés aux tests (sync_tests.rs utilisait le module monolithique
// via `use super::*`) : helpers des sous-modules restés privés.
#[cfg(test)]
pub(crate) use crate::filae::Line;
#[cfg(test)]
pub(crate) use envoi::file_name;
#[cfg(test)]
pub(crate) use media::{MediaFilae, filae_has_image, lire_media, mark_media_source};
#[cfg(test)]
pub(crate) use progression::est_frais;
#[cfg(test)]
pub(crate) use rusqlite::Connection;

#[cfg(test)]
#[path = "../sync_tests.rs"]
mod tests;
