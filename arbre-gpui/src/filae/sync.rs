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

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    connectors::{Site, SyncStatus, load_path, save_path},
    model::{PersonId, Tree},
    services::{now_iso, today_iso, validate_database},
};

use super::{
    BatchReport, Client, Failure, Line, SyncProgress, compare, compare_linked, load_links,
    log_change, may_be_sent, prepare_change, read_sheet, words, write_event,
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
    let mut report = compare_linked(&tree, &links, |id| {
        if stopped.is_some() {
            // The session is dead: fail fast without touching the network.
            return Err(Failure::SignedOut);
        }
        match read_sheet(client, id) {
            Ok(sheet) => Ok(sheet),
            Err(failure) => {
                if matches!(failure, Failure::Stopped(_) | Failure::SignedOut) {
                    stopped = Some(failure.to_string());
                }
                Err(failure)
            }
        }
    }, progress);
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
                if let Some(resolved) = &resolved {
                    if identity_known(db_path, &document, resolved)? {
                        report.already += 1;
                        break 'document;
                    }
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

fn cle_horodatage(prefixe: &str, person: PersonId) -> String {
    format!("{prefixe}{person}")
}

/// Dernière exécution réussie d'une personne (secondes epoch), si connue.
fn dernier_fait(db_path: &Path, prefixe: &str, person: PersonId) -> Option<i64> {
    let connection = open_readonly(db_path).ok()?;
    let valeur = param_value(&connection, &cle_horodatage(prefixe, person)).ok()??;
    crate::services::epoch_from_iso(&valeur)
}

/// Vrai si la personne a été traitée avec succès il y a moins de 7 jours.
fn est_frais(db_path: &Path, prefixe: &str, person: PersonId, maintenant: i64) -> bool {
    match dernier_fait(db_path, prefixe, person) {
        Some(ts) if ts <= maintenant => maintenant - ts < FRAICHEUR_SECONDES,
        // Absent, illisible ou dans le futur (changement d'horloge) :
        // on resynchronise.
        _ => false,
    }
}

/// Filtre les liens dont la personne est fraîche pour ce préfixe.
/// Retourne (liens conservés, nombre de personnes écartées par fraîcheur).
fn filtrer_recents(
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
fn marquer_fait(db_path: &Path, prefixe: &str, person: PersonId) {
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
    connection.execute("DELETE FROM parametres WHERE cle = ?1", params![PROGRESS_KEY])?;
    Ok(())
}

/// Une ligne research_log autonome (hors transaction de stockage).
fn log_research(db_path: &Path, query: &str, result: &str) -> Result<()> {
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

/// Envoie une image de document locale à Filae pour une personne, liée à un
/// événement. Applique la porte vie privée puis la règle d'unicité (ne jamais
/// envoyer une image que Filae a déjà — `filae_has_image`), puis l'upload
/// cadencé (`wait_document`) et une ligne `research_log`.
/// `additional_page` assouplit l'unicité côté événement : vrai quand il
/// s'agit d'une PAGE SUPPLÉMENTAIRE d'un acte dont une première page est déjà
/// chez Filae (actes de plusieurs vues — décision de Michel du 31/12/2026 :
/// deux pages d'un même acte peuvent coexister sur le même événement). Le
/// défaut strict reste la règle pour tout le reste.
/// Retourne la réponse de Filae (`items[0].inputId` identifie le média).
pub fn send_document(
    client: &mut Client,
    db_path: &Path,
    tree: &Tree,
    person: PersonId,
    remote_id: &str,
    file_path: &Path,
    linked_event_id: Option<i64>,
    additional_page: bool,
) -> Result<Value> {
    ensure!(
        may_be_sent(tree, person),
        "Cette personne ne doit pas quitter la base (porte vie privée)."
    );
    let blocked = if additional_page && linked_event_id.is_some() {
        // Page supplémentaire d'un même acte : l'utilisateur l'assume.
        false
    } else {
        filae_has_image(client, remote_id, None, None, linked_event_id)
            .map_err(|failure| anyhow!(failure.to_string()))?
    };
    if blocked {
        bail!("Filae a déjà une image pour cette personne ou cet événement : rien n'est envoyé.");
    }
    let bytes = std::fs::read(file_path)
        .with_context(|| format!("Impossible de lire {}", file_path.display()))?;
    let filename = file_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.jpg".to_string());
    let content_type = mime_type(&filename).unwrap_or("application/octet-stream");
    let answer = client
        .upload_media(remote_id, linked_event_id, false, &filename, content_type, &bytes)
        .map_err(|failure| anyhow!(failure.to_string()))?;
    let input_id = answer["items"][0]["inputId"].as_str().unwrap_or("?");
    log_research(
        db_path,
        &format!("n° {person}, document"),
        &format!("base → Filae : {filename} envoyé (inputId {input_id})"),
    )?;
    Ok(answer)
}

/// Métadonnées d'un média chez Filae (GET /tree/media/media?mediaGuid=…,
/// forme capturée le 31/12/2026 : tmp/sonde_media_filae.json,
/// scripts/filae-api.md §3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFilae {
    pub media_id: i64,
    pub media_guid: String,
    /// Propriétaire du média (`personGuid`).
    pub person_guid: String,
    /// Personne liée le cas échéant (`linkedPersonGuid`).
    pub linked_person_guid: Option<String>,
    pub title: String,
    pub description: String,
    pub web_address: String,
    pub media_type_id: i64,
    pub is_source: bool,
    /// Identifiants NUMÉRIQUES des événements déjà liés (`events[].eventId`).
    pub event_ids: Vec<i64>,
}

/// Lit les métadonnées d'un média chez Filae. Champs `mediaId`,
/// `mediaTypeId` et `personGuid` exigés : sans eux `add_media` enverrait un
/// corps incomplet.
pub fn lire_media(client: &mut Client, media_guid: &str) -> Result<MediaFilae> {
    let valeur = client
        .get(&format!("tree/media/media?mediaGuid={media_guid}"))
        .map_err(|failure| anyhow!(failure.to_string()))?;
    let texte = |cle: &str| valeur[cle].as_str().unwrap_or_default().trim().to_string();
    let media_id = valeur["mediaId"]
        .as_i64()
        .context("mediaId absent de la réponse Filae")?;
    let media_type_id = valeur["mediaTypeId"]
        .as_i64()
        .context("mediaTypeId absent de la réponse Filae")?;
    let person_guid = texte("personGuid");
    ensure!(!person_guid.is_empty(), "personGuid absent de la réponse Filae");
    let guid = texte("mediaGuid");
    let event_ids = valeur["events"]
        .as_array()
        .map(|events| {
            events
                .iter()
                .filter_map(|event| event["eventId"].as_i64())
                .collect()
        })
        .unwrap_or_default();
    Ok(MediaFilae {
        media_id,
        media_guid: if guid.is_empty() {
            media_guid.to_string()
        } else {
            guid
        },
        person_guid,
        linked_person_guid: Some(texte("linkedPersonGuid")).filter(|s| !s.is_empty()),
        title: texte("title"),
        description: texte("description"),
        web_address: texte("webAddress"),
        media_type_id,
        is_source: valeur["isSource"].as_bool().unwrap_or(false),
        event_ids,
    })
}

/// Marque un média comme source avec un titre lisible, via `add_media`
/// (POST /tree/media/media — scripts/filae-api.md §3.4, corps relevé dans le
/// bundle ViewIndividualSheet le 31/12/2026). `media` vient de `lire_media` :
/// description, adresse web et liaisons existantes sont RECONSERVÉES (renvoyer
/// des champs vides les effacerait) ; `event_ids` est la liste FINALE des
/// événements liés (forme numérique — un guid y est refusé, HTTP 400).
/// L'upload seul laisse déjà isSource à vrai quand le média est lié à un
/// événement — cet appel le pose explicitement et donne un titre.
pub fn mark_media_source(
    client: &mut Client,
    media: &MediaFilae,
    title: &str,
    event_ids: &[i64],
) -> Result<Value> {
    let events: Vec<Value> = event_ids
        .iter()
        .map(|id| serde_json::json!({ "eventId": id }))
        .collect();
    let body = serde_json::json!({
        "mediaId": media.media_id,
        "mediaGuid": media.media_guid,
        "title": title,
        "description": media.description,
        "webAddress": media.web_address,
        "isSource": true,
        "events": events,
        "personGuid": media.person_guid,
        "mediaTypeId": media.media_type_id,
        "isProfilePhoto": false,
    });
    client
        .add_media(&media.person_guid, &body)
        .map_err(|failure| anyhow!(failure.to_string()))
}

/// Marque un média DÉJÀ présent chez Filae comme source (inSource) avec un
/// titre lisible — phase 3c (2/2), décision de Michel du 31/12/2026. Étapes :
/// 1. porte vie privée (`may_be_sent`) ; 2. lecture des métadonnées du média ;
/// 3. le média doit appartenir à la personne liée (propriétaire `personGuid`
/// ou `linkedPersonGuid`) ; 4. les événements déjà liés sont conservés, plus
/// l'équivalent distant de l'événement local demandé le cas échéant ;
/// 5. `add_media` ; 6. ligne `research_log` (audit choisi : droit permanent +
/// audit, pas de modale par envoi). Ne téléverse aucune image et ne crée
/// aucun événement. Retourne un message lisible pour le job.
pub fn marquer_source(
    client: &mut Client,
    db_path: &Path,
    tree: &Tree,
    person: PersonId,
    remote_id: &str,
    media_guid: &str,
    titre: &str,
    evenement_local: Option<i64>,
) -> Result<String> {
    ensure!(
        may_be_sent(tree, person),
        "Cette personne ne doit pas quitter la base (porte vie privée)."
    );
    let media = lire_media(client, media_guid)?;
    ensure!(
        media.person_guid == remote_id || media.linked_person_guid.as_deref() == Some(remote_id),
        "le média {media_guid} n'appartient pas à la personne #{person} (guid Filae {remote_id}) — rien n'est modifié"
    );
    let mut event_ids = media.event_ids.clone();
    if let Some(local_id) = evenement_local {
        let fiche = read_sheet(client, remote_id)
            .map_err(|failure| anyhow!("lecture de la fiche Filae : {failure}"))?;
        let lignes = compare(tree, person, &fiche);
        let ligne = lignes
            .iter()
            .find(|l| l.local.as_ref().map(|local| local.id) == Some(local_id))
            .with_context(|| {
                format!(
                    "événement local #{local_id} introuvable dans la comparaison de la personne #{person} (vérifiez personne_id et evenement_id)"
                )
            })?;
        let distant = ligne.remote.as_ref().with_context(|| {
            format!(
                "l'événement local #{local_id} n'a pas d'équivalent chez Filae : envoyez-le d'abord (opération envoyer_evenement_document)"
            )
        })?;
        let id = distant
            .event_id()
            .context("l'événement Filae n'a pas d'identifiant numérique")?;
        if !event_ids.contains(&id) {
            event_ids.push(id);
        }
    }
    mark_media_source(client, &media, titre, &event_ids)?;
    log_research(
        db_path,
        &format!("n° {person}, média"),
        &format!(
            "base → Filae : média {media_guid} marqué source « {titre} » (mediaId {}, {} événement(s) lié(s))",
            media.media_id,
            event_ids.len()
        ),
    )?;
    Ok(format!(
        "média « {titre} » marqué comme source chez Filae (mediaId {}, {} événement(s) lié(s)) — tracé dans research_log",
        media.media_id,
        event_ids.len()
    ))
}

/// Envoie la valeur d'un événement PUIS son document à Filae quand Filae ne
/// les a pas : 1. prépare et écrit l'événement (création si absent),
/// 2. relit la fiche pour obtenir le guid de l'événement,
/// 3. envoie le document lié à cet événement.
/// La porte vie privée et la règle d'unicité s'appliquent à chaque étape.
pub fn send_event_and_document(
    client: &mut Client,
    db_path: &Path,
    tree: &Tree,
    person: PersonId,
    remote_id: &str,
    line: &Line,
    file_path: &Path,
) -> Result<Value> {
    // Avant tout échange : `write_event` envoie déjà des données à Filae.
    ensure!(
        may_be_sent(tree, person),
        "Cette personne ne doit pas quitter la base (porte vie privée)."
    );
    let sheet = read_sheet(client, remote_id).map_err(|failure| anyhow!(failure.to_string()))?;
    let change = prepare_change(&sheet, line)?;
    write_event(client, &change).map_err(|failure| anyhow!(failure.to_string()))?;
    log_change(db_path, person, line.kind, &change)?;
    // Relecture : l'événement créé a maintenant un guid sur Filae.
    let sheet = read_sheet(client, remote_id).map_err(|failure| anyhow!(failure.to_string()))?;
    let event_id = sheet
        .events
        .iter()
        .find(|event| event.kind == line.kind && words(&event.date, &event.place) == change.after)
        .and_then(|event| event.event_id())
        .context("Événement introuvable sur Filae après l'envoi.")?;
    send_document(client, db_path, tree, person, remote_id, file_path, Some(event_id), false)
}

/// The documents attached to one person: `tree/media/by-person`, paged.
fn list_media(client: &mut Client, person_guid: &str) -> Result<Vec<Value>, Failure> {
    const PAGE_SIZE: usize = 20;
    let mut all = Vec::new();
    let mut page = 1;
    loop {
        let lot = client.get(&format!(
            "tree/media/by-person?filaeDocId={person_guid}&currentPage={page}&pageSize={PAGE_SIZE}"
        ))?;
        let items = match &lot {
            Value::Array(list) => list.clone(),
            value => ["items", "results", "media"]
                .iter()
                .find_map(|key| value[*key].as_array().cloned())
                .unwrap_or_default(),
        };
        let count = items.len();
        all.extend(items);
        if count < PAGE_SIZE {
            break;
        }
        page += 1;
    }
    Ok(all)
}

fn text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value[*key].as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The document one item of the media list describes. Keys validated on a
/// real `tree/media/by-person` response captured on 2026-12-31
/// (tmp/media_ambroise.json) : `mediaGuid`, `title`, `description`,
/// `mediaUrl`, `fileName`. A « Releve » item carries no image at all.
fn document_of(value: &Value) -> Option<Document> {
    let remote_id = ["mediaGuid", "guid", "filaeDocId", "documentGuid", "id"]
        .iter()
        .find_map(|key| match &value[*key] {
            Value::String(text) if !text.is_empty() => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })?;
    let title = text(value, &["title", "titleFR", "name", "documentTitleFR"])
        .or_else(|| text(value, &["description", "fileName", "originalFileName"]))
        .unwrap_or(&remote_id)
        .to_string();
    let image_url = text(
        value,
        &["mediaUrl", "imageUrl", "url", "fileUrl", "thumbnailFileName"],
    )
    .and_then(|url| {
        if url.starts_with("http") {
            Some(url.to_string())
        } else if url.starts_with('/') {
            Some(format!("https://www.filae.com{url}"))
        } else {
            None
        }
    });
    let path = text(value, &["fileName", "thumbnail"]).map(str::to_string);
    let linked_person_guid = text(value, &["linkedPersonGuid"]).map(str::to_string);
    let act_id = text(value, &["acteId", "actGuid"]).map(str::to_string);
    let base_type_id = value["baseTypeId"].as_i64();
    Some(Document {
        remote_id,
        title,
        image_url,
        path,
        linked_person_guid,
        act_id,
        base_type_id,
    })
}

/// A page resolved through the viewer chain: what identifies it in the base.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolvedImage {
    /// Chemin IIP de l'image (pour `get_act_image`).
    image: String,
    /// `pageId` Filae de la page résolue.
    page_id: String,
    /// `civilRecordRef` de l'acte (référence lisible, ex. cote ; peut être vide).
    act_ref: String,
}

/// Règle d'unicité côté envoi (scripts/filae-api.md §1) : ne jamais envoyer à
/// Filae une image qu'il a déjà. Liste les médias de la personne et retourne
/// true si l'un porte le même acte (`acteId`), la même page (`pageId`,
/// dernier segment de `fileName`) ou est lié au même événement (`event_id`,
/// identifiant NUMÉRIQUE — forme validée sur capture réelle le 31/12/2026 :
/// les médias lient leurs événements par `eventId` numérique ; la comparaison
/// par guid reste défensive). Sans aucune identité fournie, toute image déjà
/// présente chez Filae bloque l'envoi (prudent).
/// **À appeler impérativement avant tout envoi d'image.**
pub fn filae_has_image(
    client: &mut Client,
    person_guid: &str,
    act_id: Option<&str>,
    page_id: Option<&str>,
    event_id: Option<i64>,
) -> Result<bool, Failure> {
    let items = list_media(client, person_guid)?;
    if act_id.is_none() && page_id.is_none() && event_id.is_none() {
        return Ok(!items.is_empty());
    }
    for item in &items {
        let Some(document) = document_of(item) else {
            continue;
        };
        if act_id.is_some() && document.act_id.as_deref() == act_id {
            return Ok(true);
        }
        if let Some(page_id) = page_id {
            let candidate = document
                .path
                .as_deref()
                .and_then(|path| path.rsplit('/').next())
                .map(|name| name.strip_suffix(".jpg").unwrap_or(name));
            if candidate == Some(page_id) {
                return Ok(true);
            }
        }
        if let Some(event_id) = event_id {
            let guid = event_id.to_string();
            let linked = item["events"]
                .as_array()
                .map(|events| {
                    events.iter().any(|entry| {
                        entry["id"].as_i64() == Some(event_id)
                            || entry["eventId"].as_i64() == Some(event_id)
                            || entry["eventGuid"].as_str() == Some(guid.as_str())
                            || entry.as_str() == Some(guid.as_str())
                    })
                })
                .unwrap_or(false);
            if linked {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The IIP image path of the act's page, resolved through the viewer chain
/// (scripts/filae-api.md §3.3) : `ViewerDetails` gives the act's `pageId`,
/// `documentPageDetails` gives `details.image`. `Ok(None)` when the chain does
/// not apply (no act parameters) or the act has no image ; the caller then
/// falls back to the URL the site gives, if any.
///
/// Note: the page resolved is the one the media points to, which may be a
/// table décennale rather than the register act (observed on 2026-12-31 ;
/// see filae-api.md §3.3).
fn resolve_iip_image(
    client: &mut Client,
    document: &Document,
) -> Result<Option<ResolvedImage>, Failure> {
    let (Some(act_id), Some(person), Some(base_type)) = (
        document.act_id.as_deref(),
        document.linked_person_guid.as_deref(),
        document.base_type_id,
    ) else {
        return Ok(None);
    };
    let details = client.post_json(
        "searchResult/ViewerDetails",
        &serde_json::json!({
            "ActGuid": act_id,
            "FilaeDocId": person,
            "BaseType": base_type,
        }),
    )?;
    let act = &details["act"];
    if act["hasImage"] == serde_json::json!(false) {
        return Ok(None);
    }
    let page_id = act["pageId"].as_str().unwrap_or_default();
    if page_id.is_empty() {
        return Ok(None);
    }
    let page = client.get(&format!(
        "searchResult/documentPageDetails?pageId={page_id}&goTo=-1"
    ))?;
    let image = page["details"]["image"].as_str().unwrap_or_default();
    if image.is_empty() {
        return Ok(None);
    }
    Ok(Some(ResolvedImage {
        image: image.to_string(),
        page_id: page_id.to_string(),
        act_ref: act["civilRecordRef"].as_str().unwrap_or_default().to_string(),
    }))
}

fn media_key(remote_id: &str) -> String {
    format!("filae.media.{remote_id}")
}

fn page_key(page_id: &str) -> String {
    format!("filae.page.{page_id}")
}

fn act_key(act_id: &str) -> String {
    format!("filae.acte.{act_id}")
}

fn open_readonly(db_path: &Path) -> Result<Connection> {
    Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Impossible d’ouvrir {} en lecture", db_path.display()))
}

/// La table existe-t-elle dans la base ?
fn table_exists(connection: &Connection, name: &str) -> Result<bool> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// La valeur d'un paramètre, si la table `parametres` existe.
fn param_value(connection: &Connection, key: &str) -> Result<Option<String>> {
    if !table_exists(connection, "parametres")? {
        return Ok(None);
    }
    Ok(connection
        .query_row(
            "SELECT valeur FROM parametres WHERE cle = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?)
}

/// A failure that ends the session (Filae asked to stop, or the session is
/// over) aborts the run ; any other error only fails its own document.
fn is_fatal(failure: &Failure) -> bool {
    matches!(failure, Failure::Stopped(_) | Failure::SignedOut)
}

/// The local media a previous run synced for this document, if any.
fn synced_media_id(db_path: &Path, remote_id: &str) -> Result<Option<i64>> {
    let connection = open_readonly(db_path)?;
    Ok(param_value(&connection, &media_key(remote_id))?.and_then(|v| v.parse().ok()))
}

/// Unicité, couche 2 : la page (`filae.page.<pageId>`) ou l'acte
/// (`filae.acte.<acteId>`) est-il déjà connu de la base ? Vérifié après la
/// résolution (métadonnées seulement) et AVANT tout transfert d'image.
fn identity_known(db_path: &Path, document: &Document, resolved: &ResolvedImage) -> Result<bool> {
    let connection = open_readonly(db_path)?;
    if param_value(&connection, &page_key(&resolved.page_id))?.is_some() {
        return Ok(true);
    }
    if let Some(act_id) = document.act_id.as_deref() {
        if param_value(&connection, &act_key(act_id))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Unicité, couche 3 : le contenu (sha256) existe-t-il déjà dans `media` ?
/// Filet de sécurité après transfert : les images importées manuellement sans
/// identité enregistrée ne peuvent être détectées qu'a posteriori.
fn content_known(db_path: &Path, sha256: &str) -> Result<bool> {
    let connection = open_readonly(db_path)?;
    if !table_exists(&connection, "media")? {
        return Ok(false);
    }
    Ok(connection
        .query_row(
            "SELECT 1 FROM media WHERE sha256 = ?1",
            params![sha256],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// A file name of the form `aaaabbbb_Decès_TRIN_Gabrielle.jpg`: the short
/// remote id keeps two documents of the same title apart.
fn file_name(document: &Document) -> String {
    let words: Vec<&str> = document
        .title
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let base = if words.is_empty() {
        "document".to_string()
    } else {
        words.join("_")
    };
    let short: String = document.remote_id.chars().take(8).collect();
    let extension = document
        .image_url
        .as_deref()
        .and_then(|url| url.rsplit('.').next())
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 4 && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .unwrap_or("jpg");
    format!("{short}_{base}.{extension}")
}

fn mime_type(filename: &str) -> Option<&'static str> {
    match filename.rsplit('.').next() {
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("png") => Some("image/png"),
        Some("pdf") => Some("application/pdf"),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes the image on disk and records it: a `sources` row (with the local
/// file and the act reference when known), a `media` row (with its SHA-256),
/// the `media_people` link, the identity parameters that dedup the next runs
/// (`filae.media.<guid>`, `filae.page.<pageId>`, `filae.acte.<acteId>`), and
/// one `research_log` line.
fn store_document(
    db_path: &Path,
    folder: &Path,
    person: PersonId,
    person_name: &str,
    document: &Document,
    bytes: &[u8],
    sha256: &str,
    resolved: Option<&ResolvedImage>,
) -> Result<()> {
    validate_database(db_path)?;
    let filename = file_name(document);
    let db_dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    let absolute = folder.join(&filename);
    std::fs::write(&absolute, bytes)
        .with_context(|| format!("Impossible d’écrire {}", absolute.display()))?;
    // Chemin stocké dans la base : relatif au dossier de la base quand le
    // dossier d'arrivée y est contenu (convention des lignes existantes,
    // ex. travail/sources/filae/…), séparateurs '/'.
    let stored = folder
        .strip_prefix(db_dir)
        .map(|rel| rel.join(&filename))
        .unwrap_or_else(|_| absolute.clone());
    let stored_text = stored.to_string_lossy().replace('\\', "/");
    let mut connection = Connection::open(db_path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute_batch("PRAGMA foreign_keys = ON")?;
    let tx = connection.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)",
    )?;
    let reference = resolved
        .map(|r| r.act_ref.as_str())
        .filter(|r| !r.is_empty())
        .unwrap_or(&document.remote_id);
    tx.execute(
        "INSERT INTO sources (label, url, reference, local_file, consulted) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            format!("Filae, document de {person_name}"),
            document.image_url,
            reference,
            stored_text,
            today_iso()
        ],
    )?;
    let source = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO media (source_id, filename, original_filename, sha256, mime_type)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            source,
            stored_text,
            filename,
            sha256,
            mime_type(&filename)
        ],
    )?;
    let media = tx.last_insert_rowid();
    tx.execute(
        "INSERT OR IGNORE INTO media_people (media_id, person_id, role) VALUES (?1, ?2, 'document')",
        params![media, person],
    )?;
    // Les clés d'identité qui dédupliqueront les prochains runs.
    let mut keys = vec![media_key(&document.remote_id)];
    if let Some(resolved) = resolved {
        keys.push(page_key(&resolved.page_id));
        if let Some(act_id) = document.act_id.as_deref() {
            keys.push(act_key(act_id));
        }
    }
    for key in keys {
        tx.execute(
            "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
             ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
            params![key, media.to_string()],
        )?;
    }
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'Filae', ?2, '', ?3, '')",
        params![
            today_iso(),
            format!("n° {person}, document"),
            format!("Filae → base : {} téléchargé ({filename})", document.title)
        ],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
