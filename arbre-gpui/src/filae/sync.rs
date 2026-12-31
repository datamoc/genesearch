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
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::PathBuf,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use crate::connectors::{MemoryVault, Vault};
    use crate::filae::{LocalEvent, save_link};
    use crate::services::create_database;

    const ID: &str = "7e0e582f-38cc-4c15-a1c1-31e671ca5d90";
    const OTHER: &str = "d66fdca7-c615-425f-88ab-248fef4c4522";
    const DOC_A: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    const DOC_B: &str = "22223333-4444-5555-6666-777788889999";
    const DOC_C: &str = "ccccdddd-eeee-ffff-0000-111122223333";

    /// A false Filae: `answer` turns a request into a status, headers and a body.
    fn serve(
        listener: TcpListener,
        answer: impl Fn(&str) -> (u16, String, Vec<u8>) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let size = stream.read(&mut buffer).unwrap_or(0);
                    request.extend_from_slice(&buffer[..size]);
                    let text = String::from_utf8_lossy(&request);
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .lines()
                            .filter_map(|line| line.split_once(": "))
                            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, value)| value.parse().ok())
                            .unwrap_or(0);
                        body.len() >= length
                    });
                    if complete || size == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let (status, headers, body) = answer(&text);
                kept.lock().unwrap().push(text);
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                );
                let _ = stream.write_all(&body);
            }
        });
        (address, seen)
    }

    fn bind() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        (listener, address)
    }

    fn json_body(text: &str) -> (u16, String, Vec<u8>) {
        (
            200,
            "content-type: application/json\r\n".to_string(),
            text.as_bytes().to_vec(),
        )
    }

    fn token_server(request: &str) -> (u16, String, Vec<u8>) {
        if request.starts_with("POST /connect/token") {
            return json_body(
                r#"{"access_token":"jeton","refresh_token":"suite","expires_in":3600}"#,
            );
        }
        (200, String::new(), b"page".to_vec())
    }

    fn signed_in_client(address: &str, document_pace: Duration) -> Client {
        let vault = MemoryVault::new();
        vault.store("arbre-gpui Filae", "session", Some("suite"));
        let mut client = Client::with(
            address,
            address,
            Duration::ZERO,
            document_pace,
            Box::new(vault),
        );
        // The false Filae answers the refresh-token exchange.
        assert_eq!(client.resume(), Ok(true));
        client
    }

    fn sample(label: &str) -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!(
            "arbre-gpui-filae-sync-{}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let database = folder.join("arbre.db");
        create_database(&database, None).unwrap();
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "INSERT INTO persons (id, full_name) VALUES
                   (1, 'Anne ANCIENNE'), (2, 'Luc RECENT'), (3, 'Sam SANS LIEN');
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                   (10, 1, 'naissance', '25 NOV 1731', 'Bourg, France'),
                   (11, 1, 'décès', '15 OCT 1814', 'Bourg, France'),
                   (12, 2, 'naissance', '1950', NULL);",
            )
            .unwrap();
        (folder, database)
    }

    #[test]
    fn a_media_item_is_parsed_as_captured() {
        // The real first item of tmp/media_ambroise.json (Ambroise SCHNEIDER,
        // captured on 2026-12-31): an « Archive » with its vignette.
        let item = serde_json::json!({
            "mediaId": 1271595622,
            "mediaGuid": "aa35a9a7-cdb9-4572-ba8d-890799f99288",
            "personGuid": "3adbec98-4434-4582-80ac-3e31a0a1beff",
            "linkedPersonGuid": "e8197ad6-7f34-48a3-9716-8be741ec1d43",
            "mediaType": "Archive",
            "description": "Etat civil - Archives de la Moselle",
            "title": "Décès",
            "fileName": "/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg",
            "mediaUrl": "https://www.filae.com/geneadoc/th/90x90/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg",
            "acteId": "81fb47e9-d5ab-4e89-8a3b-8589816b0209",
            "baseTypeId": 4,
            "thumbnail": "/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg"
        });
        let document = document_of(&item).unwrap();
        assert_eq!(document.remote_id, "aa35a9a7-cdb9-4572-ba8d-890799f99288");
        assert_eq!(document.title, "Décès");
        assert_eq!(
            document.image_url.as_deref(),
            Some("https://www.filae.com/geneadoc/th/90x90/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg")
        );
        assert_eq!(
            document.path.as_deref(),
            Some("/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg")
        );
        assert_eq!(
            document.linked_person_guid.as_deref(),
            Some("e8197ad6-7f34-48a3-9716-8be741ec1d43")
        );
        assert_eq!(
            document.act_id.as_deref(),
            Some("81fb47e9-d5ab-4e89-8a3b-8589816b0209")
        );
        assert_eq!(document.base_type_id, Some(4));
        // The real second item: a « Releve » index record. It carries the act
        // parameters but no image (no fileName, no mediaUrl) : the viewer
        // chain answers hasImage = false.
        let releve = serde_json::json!({
            "mediaId": 1271595647,
            "mediaGuid": "988341c5-ff1b-4464-b95b-77a183483a7d",
            "linkedPersonGuid": "194ff240-73ac-4340-81ab-e07ce5ce13ae",
            "mediaType": "Releve",
            "description": "Etat-civil - Relevés associatifs",
            "title": "Mariage",
            "acteId": "df9918f6-a0ae-42ec-80fa-63629d55cb70",
            "baseTypeId": 2
        });
        let document = document_of(&releve).unwrap();
        assert_eq!(document.remote_id, "988341c5-ff1b-4464-b95b-77a183483a7d");
        assert_eq!(document.title, "Mariage");
        assert_eq!(document.image_url, None);
        assert_eq!(document.path, None);
        assert_eq!(
            document.act_id.as_deref(),
            Some("df9918f6-a0ae-42ec-80fa-63629d55cb70")
        );
        assert_eq!(
            document.linked_person_guid.as_deref(),
            Some("194ff240-73ac-4340-81ab-e07ce5ce13ae")
        );
        assert_eq!(document.base_type_id, Some(2));
        // Defensive fallbacks: a relative address is made absolute, a bare
        // file name is not a URL, and an item without identifier is refused.
        let relative = serde_json::json!({"guid": DOC_B, "url": "/geneadoc/x.jpg"});
        assert_eq!(
            document_of(&relative).unwrap().image_url.as_deref(),
            Some("https://www.filae.com/geneadoc/x.jpg")
        );
        let bare = serde_json::json!({"guid": DOC_B, "thumbnailFileName": "x.jpg"});
        assert_eq!(document_of(&bare).unwrap().image_url, None);
        assert_eq!(document_of(&serde_json::json!({"title": "sans id"})), None);
    }

    #[test]
    fn file_names_are_stable_and_unique() {
        let document = Document {
            remote_id: DOC_A.to_string(),
            title: "Décès TRIN Gabrielle, p.3/137".to_string(),
            image_url: Some("https://www.filae.com/geneadoc/x/page.jpeg".to_string()),
            path: Some("/x/page.jpeg".to_string()),
            linked_person_guid: None,
            act_id: None,
            base_type_id: None,
        };
        assert_eq!(
            file_name(&document),
            "aaaabbbb_Décès_TRIN_Gabrielle_p_3_137.jpeg"
        );
        let untitled = Document {
            remote_id: DOC_B.to_string(),
            title: "…".to_string(),
            image_url: None,
            path: None,
            linked_person_guid: None,
            act_id: None,
            base_type_id: None,
        };
        assert_eq!(file_name(&untitled), "22223333_document.jpg");
    }

    #[test]
    fn documents_are_downloaded_deduped_and_journaled() {
        let (listener, address) = bind();
        let image = b"\xff\xd8\xffimage".to_vec();
        let base = address.clone();
        let served_image = image.clone();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&format!(
                    r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg",
                         "linkedPersonGuid":"LP-1","acteId":"ACT-1","baseTypeId":4}},
                       {{"mediaGuid":"{DOC_B}","title":"Acte B","mediaUrl":"{base}/geneadoc/b.jpg"}},
                       {{"mediaGuid":"{DOC_C}","mediaType":"Releve","title":"Relevé","description":"Etat-civil - Relevés associatifs"}}]"#
                ));
            }
            // La chaîne pleine résolution (scripts/filae-api.md §3.3).
            if request.starts_with("POST /api2/searchResult/ViewerDetails") {
                return json_body(r#"{"act":{"pageId":"PAGE-1","hasImage":true},"document":{}}"#);
            }
            if request.starts_with("GET /api2/searchResult/documentPageDetails") {
                return json_body(
                    r#"{"details":{"image":"R/u/v/acte.jp2","currentPage":23,"nbPages":144}}"#,
                );
            }
            if request.starts_with("GET /iipsrv?FIF=R/u/v/acte.jp2&CVT=jpeg") {
                return (200, "content-type: image/jpeg\r\n".to_string(), served_image.clone());
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("documents");
        save_link(&database, 1, ID).unwrap();
        save_link(&database, 2, OTHER).unwrap();
        // Document B was synced by a previous run.
        Connection::open(&database)
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
                 INSERT INTO parametres (cle, valeur) VALUES ('filae.media.{DOC_B}', '99');"
            ))
            .unwrap();
        let documents = folder.join("documents");
        let mut client = signed_in_client(&address, Duration::ZERO);

        let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
        assert_eq!(
            report,
            SyncReport {
                recents: 0,
                persons: 1,
                skipped: 1, // Luc RÉCENT, né en 1950 : la porte vie privée le garde
                downloaded: 1,
                already: 1,
                sans_image: 1, // le « Releve » n'a pas d'image
                failed: 0
            }
        );
        let files: Vec<_> = std::fs::read_dir(&documents)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, vec![format!("{}_Acte_A.jpg", &DOC_A[..8])]);
        let connection = Connection::open(&database).unwrap();
        let (sha, mime): (String, String) = connection
            .query_row("SELECT sha256, mime_type FROM media", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(sha, hex(&Sha256::digest(&image)));
        assert_eq!(mime, "image/jpeg");
        let linked: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM media_people WHERE person_id = 1 AND role = 'document'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(linked, 1);
        let logged: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM research_log WHERE base = 'Filae' AND query LIKE '%document%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 1);

        // A second run downloads nothing: both images are known, the « Releve »
        // still has no image. Force=true : ce test vérifie l'idempotence par
        // marqueurs media, pas la fenêtre de fraîcheur (test dédié plus bas).
        let again = sync_documents(&mut client, &database, &documents, &mut |_| {}, true).unwrap();
        assert_eq!(again.downloaded, 0);
        assert_eq!(again.already, 2);
        assert_eq!(again.sans_image, 1);
        // Troisième lot SANS force (règle de Michel du 31/12/2026) : la
        // personne 1 a été horodatée au premier passage → écartée par la
        // fenêtre de 7 jours, sans aucune nouvelle requête réseau. La
        // personne privée, jamais horodatée, est réévaluée (porte vie privée).
        let requetes_avant = seen.lock().unwrap().len();
        let troisieme =
            sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
        assert_eq!(troisieme.recents, 1);
        assert_eq!(troisieme.persons, 0);
        assert_eq!(troisieme.downloaded, 0);
        assert_eq!(troisieme.skipped, 1);
        assert_eq!(seen.lock().unwrap().len(), requetes_avant);
        // The private person was never asked for, and the full-resolution
        // chain was followed for the act.
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|request| request.contains(ID)));
        assert!(!seen.iter().any(|request| request.contains(OTHER)));
        assert!(
            seen.iter().any(|request| {
                request.starts_with("POST /api2/searchResult/ViewerDetails")
                    && request.contains("ACT-1")
                    && request.contains("LP-1")
                    && request.contains("BaseType")
            })
        );
        assert!(
            seen.iter().any(|request| {
                request.starts_with("GET /api2/searchResult/documentPageDetails")
                    && request.contains("pageId=PAGE-1")
                    && request.contains("goTo=-1")
            })
        );
        assert!(
            seen.iter()
                .any(|request| request.starts_with("GET /iipsrv?FIF=R/u/v/acte.jp2&CVT=jpeg"))
        );
        drop(seen);
        drop(connection);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn documents_report_progress_as_they_are_processed() {
        let (listener, address) = bind();
        let base = address.clone();
        let (_, _seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&format!(
                    r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg"}},
                       {{"mediaGuid":"{DOC_B}","title":"Acte B","mediaUrl":"{base}/geneadoc/b.jpg"}}]"#
                ));
            }
            // Two different images, or the content-unicity layer would dedupe.
            if request.starts_with("GET /geneadoc/a.jpg") {
                return (
                    200,
                    "content-type: image/jpeg\r\n".to_string(),
                    b"\xff\xd8\xffimage-A".to_vec(),
                );
            }
            if request.starts_with("GET /geneadoc/b.jpg") {
                return (
                    200,
                    "content-type: image/jpeg\r\n".to_string(),
                    b"\xff\xd8\xffimage-B".to_vec(),
                );
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("progress");
        save_link(&database, 1, ID).unwrap();
        save_link(&database, 2, OTHER).unwrap();
        let documents = folder.join("documents");
        let mut client = signed_in_client(&address, Duration::ZERO);

        let mut calls: Vec<SyncProgress> = Vec::new();
        let report = sync_documents(&mut client, &database, &documents, &mut |p| {
            calls.push(p.clone());
        }, false)
        .unwrap();
        assert_eq!(report.downloaded, 2);
        assert_eq!(report.skipped, 1); // Luc RECENT, né en 1950 : vie privée

        // Person 1 start, one call per document, then person 2 start (skipped
        // by the privacy gate, so no document call for her).
        assert_eq!(
            calls,
            vec![
                SyncProgress {
                    person_index: 1,
                    persons_total: 2,
                    documents_done: 0,
                    current: "Anne ANCIENNE".to_string(),
                },
                SyncProgress {
                    person_index: 1,
                    persons_total: 2,
                    documents_done: 1,
                    current: "Acte A".to_string(),
                },
                SyncProgress {
                    person_index: 1,
                    persons_total: 2,
                    documents_done: 2,
                    current: "Acte B".to_string(),
                },
                SyncProgress {
                    person_index: 2,
                    persons_total: 2,
                    documents_done: 2,
                    current: "Luc RECENT".to_string(),
                },
            ]
        );
        assert_eq!(calls[0].display(), "Anne ANCIENNE · personne 1/2");
        assert_eq!(calls[1].display(), "Acte A · 1 document(s) · personne 1/2");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_known_page_identity_is_never_downloaded() {
        // Couche 2 : `filae.page.<pageId>` existe déjà → la résolution a lieu
        // (métadonnées) mais AUCUN transfert d'image.
        let (listener, address) = bind();
        let base = address.clone();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&format!(
                    r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg",
                         "linkedPersonGuid":"LP-1","acteId":"ACT-1","baseTypeId":4}}]"#
                ));
            }
            if request.starts_with("POST /api2/searchResult/ViewerDetails") {
                return json_body(r#"{"act":{"pageId":"PAGE-1","hasImage":true},"document":{}}"#);
            }
            if request.starts_with("GET /api2/searchResult/documentPageDetails") {
                return json_body(r#"{"details":{"image":"R/u/v/acte.jp2"}}"#);
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("identity");
        save_link(&database, 1, ID).unwrap();
        Connection::open(&database)
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
                 INSERT INTO parametres (cle, valeur) VALUES ('filae.page.PAGE-1', '5');"
            ))
            .unwrap();
        let documents = folder.join("documents");
        let mut client = signed_in_client(&address, Duration::ZERO);

        let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
        assert_eq!(report.downloaded, 0);
        assert_eq!(report.already, 1);
        let seen = seen.lock().unwrap();
        // La résolution (métadonnées) a bien eu lieu…
        assert!(
            seen.iter()
                .any(|r| r.starts_with("POST /api2/searchResult/ViewerDetails"))
        );
        // … mais aucun transfert d'image.
        assert!(!seen.iter().any(|r| r.starts_with("GET /iipsrv")));
        assert!(!seen.iter().any(|r| r.starts_with("GET /geneadoc")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_already_known_content_is_not_stored_twice() {
        // Couche 3 : le sha256 du contenu existe déjà dans `media` → le
        // transfert a lieu mais rien n'est écrit ni stocké en double.
        let (listener, address) = bind();
        let image = b"\xff\xd8\xffimage".to_vec();
        let base = address.clone();
        let served = image.clone();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&format!(
                    r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg"}}]"#
                ));
            }
            if request.starts_with("GET /geneadoc/a.jpg") {
                return (200, "content-type: image/jpeg\r\n".to_string(), served.clone());
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("content");
        save_link(&database, 1, ID).unwrap();
        let sha256 = hex(&Sha256::digest(&image));
        Connection::open(&database)
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO media (filename, sha256) VALUES ('existant.jpg', '{sha256}');"
            ))
            .unwrap();
        let documents = folder.join("documents");
        let mut client = signed_in_client(&address, Duration::ZERO);

        let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
        assert_eq!(report.downloaded, 0);
        assert_eq!(report.already, 1);
        // Rien n'a été écrit ni stocké en double.
        assert_eq!(
            std::fs::read_dir(&documents).unwrap().count(),
            0,
            "aucun fichier ne doit être écrit"
        );
        let count: i64 = Connection::open(&database)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM media", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1, "toujours une seule ligne media");
        assert!(seen.lock().unwrap().iter().any(|r| r.starts_with("GET /geneadoc/a.jpg")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn filae_has_image_detects_the_same_act_or_page() {
        // Règle côté envoi : Filae a déjà l'image → ne pas la lui envoyer.
        let (listener, address) = bind();
        let (_, _) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&format!(
                    r#"[{{"mediaGuid":"{DOC_A}","title":"Acte","acteId":"ACT-1",
                         "fileName":"/doc/81/5d/PAGE-1.jpg"}}]"#
                ));
            }
            (404, String::new(), Vec::new())
        });
        let mut client = signed_in_client(&address, Duration::ZERO);
        assert_eq!(
            filae_has_image(&mut client, ID, Some("ACT-1"), None, None).unwrap(),
            true,
            "même acteId"
        );
        assert_eq!(
            filae_has_image(&mut client, ID, None, Some("PAGE-1"), None).unwrap(),
            true,
            "même page (fileName)"
        );
        assert_eq!(
            filae_has_image(&mut client, ID, Some("ACT-X"), Some("PAGE-X"), None).unwrap(),
            false,
            "image inconnue de Filae"
        );
    }

    #[test]
    fn upload_media_sends_multipart_with_params() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("POST /api2/tree/media/content") {
                return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
            }
            (404, String::new(), Vec::new())
        });
        let mut client = signed_in_client(&address, Duration::ZERO);
        let answer = client
            .upload_media(ID, Some(101), false, "acte de décès.jpg", "image/jpeg", b"JPEGDATA-123")
            .unwrap();
        assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
        let seen = seen.lock().unwrap();
        let upload = seen
            .iter()
            .find(|r| r.starts_with("POST /api2/tree/media/content"))
            .expect("requête d'upload");
        assert!(upload.contains(&format!("filaeDocId={ID}")));
        assert!(upload.contains("isProfilePhoto=false"));
        assert!(upload.contains("linkedEventId=101"));
        assert!(upload.contains("multipart/form-data; boundary="));
        assert!(upload.contains("name=\"files\"; filename=\"acte de d_c_s.jpg\""));
        assert!(upload.contains("Content-Type: image/jpeg"));
        assert!(upload.contains("JPEGDATA-123"));
    }

    #[test]
    fn mark_media_source_posts_metadata() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("POST /api2/tree/media/media") {
                return json_body(r#"{"ok":true}"#);
            }
            (404, String::new(), Vec::new())
        });
        let mut client = signed_in_client(&address, Duration::ZERO);
        let media = MediaFilae {
            media_id: 42,
            media_guid: "MED-1".to_string(),
            person_guid: ID.to_string(),
            linked_person_guid: None,
            title: "Décès".to_string(),
            description: "Etat civil".to_string(),
            web_address: String::new(),
            media_type_id: 1,
            is_source: false,
            event_ids: vec![101],
        };
        let answer =
            mark_media_source(&mut client, &media, "Acte de naissance - X", &[101]).unwrap();
        assert_eq!(answer["ok"], true);
        let seen = seen.lock().unwrap();
        let call = seen
            .iter()
            .find(|r| r.starts_with("POST /api2/tree/media/media"))
            .expect("appel addMedia");
        assert!(call.contains(&format!("filaeDocId={ID}")));
        // send_json pretty-imprime : espace après les deux-points.
        assert!(call.contains("\"isSource\": true"));
        assert!(call.contains("\"mediaGuid\": \"MED-1\""));
        assert!(call.contains("\"eventId\": 101"));
        assert!(call.contains("\"title\": \"Acte de naissance - X\""));
        // Les champs existants sont reconservés, pas effacés.
        assert!(call.contains("\"description\": \"Etat civil\""));
        assert!(call.contains("\"mediaTypeId\": 1"));
    }

    #[test]
    fn lire_media_parse_la_forme_capturee() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
                // Forme capturée en réel le 31/12/2026 (tmp/sonde_media_filae.json).
                return json_body(&format!(
                    r#"{{"mediaId": 1271595622, "mediaGuid": "MED-1", "personGuid": "{ID}",
                         "linkedPersonGuid": "e8197ad6-7f34-48a3-9716-8be741ec1d43",
                         "mediaTypeId": 6, "mediaType": "Archive", "isSource": false,
                         "description": "Etat civil - Archives de la Moselle", "title": "Décès",
                         "events": [{{"eventId": 101}}],
                         "acteId": "81fb47e9-d5ab-4e89-8a3b-8589816b0209"}}"#
                ));
            }
            (404, String::new(), Vec::new())
        });
        let mut client = signed_in_client(&address, Duration::ZERO);
        let media = lire_media(&mut client, "MED-1").unwrap();
        assert_eq!(media.media_id, 1271595622);
        assert_eq!(media.media_guid, "MED-1");
        assert_eq!(media.person_guid, ID);
        assert_eq!(
            media.linked_person_guid.as_deref(),
            Some("e8197ad6-7f34-48a3-9716-8be741ec1d43")
        );
        assert_eq!(media.media_type_id, 6);
        assert_eq!(media.title, "Décès");
        assert_eq!(media.description, "Etat civil - Archives de la Moselle");
        assert!(!media.is_source);
        assert_eq!(media.event_ids, vec![101]);
        let seen = seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|r| r.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1"))
        );
    }

    #[test]
    fn marquer_source_conserve_les_liaisons_et_trace() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
                return json_body(&format!(
                    r#"{{"mediaId": 42, "mediaGuid": "MED-1", "personGuid": "{ID}",
                         "mediaTypeId": 6, "isSource": false, "description": "Etat civil",
                         "title": "Décès", "events": [{{"eventId": 101}}]}}"#
                ));
            }
            if request.starts_with("POST /api2/tree/media/media") {
                return json_body(r#"{"ok":true}"#);
            }
            (404, String::new(), Vec::new())
        });
        let (_folder, database) = sample("marquer");
        let tree = Tree::load(&database).unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);
        let message = marquer_source(
            &mut client,
            &database,
            &tree,
            1,
            ID,
            "MED-1",
            "Acte de décès d'Anne",
            None,
        )
        .unwrap();
        assert!(message.contains("marqué comme source"));
        assert!(message.contains("1 événement(s)"));
        let seen = seen.lock().unwrap();
        let call = seen
            .iter()
            .find(|r| r.starts_with("POST /api2/tree/media/media"))
            .expect("appel addMedia");
        assert!(call.contains("\"isSource\": true"));
        assert!(
            call.contains("\"eventId\": 101"),
            "liaison existante conservée"
        );
        assert!(
            call.contains("\"description\": \"Etat civil\""),
            "description conservée"
        );
        assert!(call.contains("\"title\": \"Acte de décès d'Anne\""));
        // Audit : une ligne research_log a été écrite.
        let connection = Connection::open(&database).unwrap();
        let trace: String = connection
            .query_row(
                "SELECT result FROM research_log ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(trace.contains("MED-1") && trace.contains("marqué source"));
    }

    #[test]
    fn marquer_source_refuse_un_media_d_une_autre_personne() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
                return json_body(
                    r#"{"mediaId": 42, "mediaGuid": "MED-1", "personGuid": "AUTRE-GUID",
                         "mediaTypeId": 6, "isSource": false, "events": []}"#,
                );
            }
            (404, String::new(), Vec::new())
        });
        let (_folder, database) = sample("marquer-autre");
        let tree = Tree::load(&database).unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);
        let erreur = marquer_source(&mut client, &database, &tree, 1, ID, "MED-1", "Titre", None)
            .unwrap_err();
        assert!(erreur.to_string().contains("n'appartient pas"));
        let seen = seen.lock().unwrap();
        assert!(
            !seen
                .iter()
                .any(|r| r.starts_with("POST /api2/tree/media/media")),
            "aucun addMedia ne doit partir"
        );
    }

    #[test]
    fn marquer_source_applique_la_porte_vie_privee() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            (404, String::new(), Vec::new())
        });
        let (_folder, database) = sample("marquer-privee");
        let tree = Tree::load(&database).unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);
        // Personne 2 « Luc RECENT », né en 1950 : potentiellement vivant.
        let erreur = marquer_source(&mut client, &database, &tree, 2, ID, "MED-1", "Titre", None)
            .unwrap_err();
        assert!(erreur.to_string().contains("porte vie privée"));
        let seen = seen.lock().unwrap();
        assert!(
            !seen
                .iter()
                .any(|r| r.starts_with("GET /api2/tree/media/media")),
            "aucune lecture réseau avant le refus"
        );
    }

    #[test]
    fn send_document_checks_privacy_unicity_then_uploads() {
        let (listener, address) = bind();
        let media_json = std::sync::Arc::new(std::sync::Mutex::new(String::from("[]")));
        let media = std::sync::Arc::clone(&media_json);
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body(&media.lock().unwrap());
            }
            if request.starts_with("POST /api2/tree/media/content") {
                return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("send");
        let tree = Tree::load(&database).unwrap();
        let file = folder.join("acte.jpg");
        std::fs::write(&file, b"\xff\xd8image").unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);

        // Porte vie privée : Luc RÉCENT (né 1950) ne part jamais.
        assert!(send_document(&mut client, &database, &tree, 2, OTHER, &file, None, false).is_err());
        assert!(!seen.lock().unwrap().iter().any(|r| r.contains("media/content")));

        // Unicité : Filae a déjà une image liée à l'événement 101 → rien n'est envoyé.
        *media_json.lock().unwrap() =
            r#"[{"mediaGuid":"M-1","title":"Acte","events":[{"eventId":101}]}]"#.to_string();
        let error = send_document(&mut client, &database, &tree, 1, ID, &file, Some(101), false)
            .unwrap_err();
        assert!(error.to_string().contains("déjà une image"));
        assert!(!seen.lock().unwrap().iter().any(|r| r.contains("media/content")));

        // Chemin nominal : aucune image chez Filae → upload lié à l'événement 102.
        *media_json.lock().unwrap() = "[]".to_string();
        let answer =
            send_document(&mut client, &database, &tree, 1, ID, &file, Some(102), false).unwrap();
        assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
        let requests = seen.lock().unwrap();
        let upload = requests
            .iter()
            .find(|r| r.starts_with("POST /api2/tree/media/content"))
            .expect("upload");
        assert!(upload.contains("linkedEventId=102"));
        assert!(upload.contains("filename=\"acte.jpg\""));
        drop(requests);
        let logged: i64 = Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM research_log WHERE base = 'Filae' AND result LIKE 'base → Filae%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 1);

        // Page supplémentaire d'un même acte (décision de Michel du 31/12/2026) :
        // l'événement a déjà un média lié, mais additional_page l'autorise.
        *media_json.lock().unwrap() =
            r#"[{"mediaGuid":"M-1","title":"Acte p.1","events":[{"eventId":101}]}]"#.to_string();
        let answer =
            send_document(&mut client, &database, &tree, 1, ID, &file, Some(101), true).unwrap();
        assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST /api2/tree/media/content"))
            .count()
            >= 2);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn send_event_and_document_refuses_a_private_person_before_any_request() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            json_body("[]")
        });
        let (folder, database) = sample("sendprivate");
        let tree = Tree::load(&database).unwrap();
        let file = folder.join("acte.jpg");
        std::fs::write(&file, b"\xff\xd8image").unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);
        let line = Line {
            kind: "naissance",
            local: Some(LocalEvent {
                id: 12,
                date: "1950".to_string(),
                place: "Bourg, France".to_string(),
            }),
            remote: None,
        };
        // Personne 2 « Luc RECENT », né en 1950 : potentiellement vivant.
        let erreur =
            send_event_and_document(&mut client, &database, &tree, 2, ID, &line, &file).unwrap_err();
        assert!(erreur.to_string().contains("porte vie privée"));
        assert!(!seen.lock().unwrap().iter().any(|request| request.contains("/api2/")));
    }

    #[test]
    fn send_event_and_document_sends_value_then_document() {
        let (listener, address) = bind();
        let event_calls = std::sync::Arc::new(std::sync::Mutex::new(0usize));
        let calls = std::sync::Arc::clone(&event_calls);
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/person?") {
                return json_body(r#"{"firstname":"Anne","lastname":"ANCIENNE"}"#);
            }
            if request.starts_with("GET /api2/tree/event/by-person?") {
                let mut n = calls.lock().unwrap();
                *n += 1;
                // Avant l'envoi : aucun événement. Après : l'événement créé.
                return if *n == 1 {
                    json_body("[]")
                } else {
                    json_body(
                        r#"[{"type":"DEAT","dateText":"15 OCT 1814","relation":"Sujet",
                             "id":101,"eventGuid":"EVT-1","place":{"FullName":"Bourg, France"}}]"#,
                    )
                };
            }
            if request.starts_with("GET /api2/tree/relationship/by-person?") {
                return json_body("[]");
            }
            if request.starts_with("POST /api2/tree/event/event") {
                return json_body("{}");
            }
            if request.starts_with("GET /api2/tree/media/by-person") {
                return json_body("[]");
            }
            if request.starts_with("POST /api2/tree/media/content") {
                return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("sendflow");
        let tree = Tree::load(&database).unwrap();
        let file = folder.join("acte.jpg");
        std::fs::write(&file, b"\xff\xd8image").unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);
        // Filae n'a pas le décès : la ligne n'a pas de côté distant.
        let line = Line {
            kind: "décès",
            local: Some(LocalEvent {
                id: 11,
                date: "15 OCT 1814".to_string(),
                place: "Bourg, France".to_string(),
            }),
            remote: None,
        };

        let answer =
            send_event_and_document(&mut client, &database, &tree, 1, ID, &line, &file).unwrap();
        assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
        let seen = seen.lock().unwrap();
        let event_pos = seen
            .iter()
            .position(|r| r.starts_with("POST /api2/tree/event/event"))
            .expect("envoi de l'événement");
        let upload_pos = seen
            .iter()
            .position(|r| r.starts_with("POST /api2/tree/media/content"))
            .expect("envoi du document");
        assert!(event_pos < upload_pos, "l'événement part avant le document");
        let upload = &seen[upload_pos];
        assert!(upload.contains("linkedEventId=101"));
        // Le corps de l'événement créé porte la date et le lieu locaux.
        let event = &seen[event_pos];
        assert!(event.contains("15 OCT 1814") && event.contains("Bourg, France"));
        drop(seen);
        let logged: i64 = Connection::open(&database)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM research_log WHERE base = 'Filae'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 2, "une ligne pour l'événement, une pour le document");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn no_act_parameters_means_no_viewer_chain() {
        // A « Releve » or a plain photo: the chain does not apply and no
        // request is made.
        let (listener, address) = bind();
        let (_, seen) = serve(listener, token_server);
        let mut client = signed_in_client(&address, Duration::ZERO);
        let document = Document {
            remote_id: DOC_A.to_string(),
            title: "Relevé".to_string(),
            image_url: None,
            path: None,
            linked_person_guid: None,
            act_id: None,
            base_type_id: None,
        };
        assert_eq!(resolve_iip_image(&mut client, &document).unwrap(), None);
        assert_eq!(seen.lock().unwrap().len(), 1); // seulement l'échange du jeton
    }

    #[test]
    fn one_document_every_document_pace() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            (
                200,
                "content-type: image/jpeg\r\n".to_string(),
                b"\xff\xd8image".to_vec(),
            )
        });
        let mut client = signed_in_client(&address, Duration::from_millis(100));
        let url = format!("{address}/geneadoc/a.jpg");
        let start = Instant::now();
        client.get_bytes(&url).unwrap();
        let first = start.elapsed();
        let second_start = Instant::now();
        client.get_bytes(&url).unwrap();
        let second = second_start.elapsed();
        // The first download is immediate, the second waits the pace (less the
        // time the first request took).
        assert!(first < Duration::from_millis(100));
        assert!(second >= Duration::from_millis(90));
        assert_eq!(seen.lock().unwrap().len(), 3); // token + 2 images
    }

    #[test]
    fn the_bearer_never_leaves_the_site() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, token_server);
        let mut client = signed_in_client(&address, Duration::ZERO);
        assert!(client.get_bytes("https://exemple.org/x.jpg").is_err());
        // Only the token exchange was seen: nothing was sent to the other host.
        assert_eq!(seen.lock().unwrap().len(), 1);

        // A control page is never saved as an image.
        let (listener, address) = bind();
        let (_, _) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            (
                200,
                "content-type: text/html\r\n".to_string(),
                b"<html>controle</html>".to_vec(),
            )
        });
        let mut client = signed_in_client(&address, Duration::ZERO);
        assert!(matches!(
            client.get_bytes(&format!("{address}/geneadoc/a.jpg")),
            Err(Failure::Stopped(_))
        ));
    }

    #[test]
    fn a_tree_sync_reads_the_linked_sheets_and_records_the_run() {
        let (listener, address) = bind();
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            if request.starts_with("GET /api2/tree/person?") {
                return json_body(r#"{"firstname":"Anne","lastname":"ANCIENNE"}"#);
            }
            if request.starts_with("GET /api2/tree/event/by-person?") {
                return json_body(
                    r#"[{"type":"BIRT","dateText":"25 NOV 1731","relation":"Sujet",
                         "place":{"FullName":"Bourg, France"}},
                        {"type":"DEAT","dateText":"15 OCT 1814","relation":"Sujet",
                         "place":{"FullName":"Bourg, France"}}]"#,
                );
            }
            if request.starts_with("GET /api2/tree/relationship/by-person?") {
                return json_body(&format!(
                    r#"[{{"personguid":"{ID}","firstname":"Anne","lastname":"ANCIENNE"}}]"#
                ));
            }
            (404, String::new(), Vec::new())
        });
        let (folder, database) = sample("tree");
        save_link(&database, 1, ID).unwrap();
        save_link(&database, 2, OTHER).unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);

        let report = sync_tree(&mut client, &database, &mut |_| {}, false).unwrap();
        assert_eq!(report.read(), 1);
        assert_eq!(report.skipped, 1); // Luc RÉCENT, né en 1950
        assert_eq!(report.differing(), 0); // naissance et décès concordent

        let session = load_path(&database, Site::Filae).unwrap();
        assert_eq!(session.status, SyncStatus::Success);
        assert!(session.last_started.is_some());
        assert!(session.last_completed.is_some());
        assert_eq!(
            session.last_report.as_deref(),
            Some("1 fiches lues, 0 en échec, 0 différentes, 1 écartées (vie privée), 0 récentes ignorées (7 jours)")
        );
        // The private person was never asked for.
        assert!(!seen.lock().unwrap().iter().any(|request| request.contains(OTHER)));
        // Second lot SANS force (règle de Michel du 31/12/2026) : la fiche lue
        // est fraîche (< 7 jours) → écartée par la fenêtre, sans nouvelle
        // requête réseau ; la personne privée est réévaluée (porte vie privée).
        let requetes_avant = seen.lock().unwrap().len();
        let second = sync_tree(&mut client, &database, &mut |_| {}, false).unwrap();
        assert_eq!(second.recents, 1);
        assert_eq!(second.read(), 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(seen.lock().unwrap().len(), requetes_avant);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_stopped_session_fails_the_tree_sync() {
        let (listener, address) = bind();
        let (_, _) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return token_server(request);
            }
            (429, String::new(), Vec::new())
        });
        let (folder, database) = sample("stopped");
        save_link(&database, 1, ID).unwrap();
        let mut client = signed_in_client(&address, Duration::ZERO);

        assert!(sync_tree(&mut client, &database, &mut |_| {}, false).is_err());
        let session = load_path(&database, Site::Filae).unwrap();
        assert_eq!(session.status, SyncStatus::Failed);
        assert!(session.last_error.is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn fraicheur_filtre_les_recents_sauf_force() {
        let (folder, database) = sample("fraicheur");
        let connection = Connection::open(&database).unwrap();
        connection
            .execute_batch(&format!(
                "INSERT INTO parametres (cle, valeur) VALUES
                   ('filae.docs.1', '{}'),
                   ('filae.docs.2', '2020-01-01T00:00:00Z'),
                   ('filae.docs.3', 'pas une date'),
                   ('filae.docs.4', '2999-01-01T00:00:00Z');",
                now_iso()
            ))
            .unwrap();
        drop(connection);
        let liens: std::collections::HashMap<PersonId, String> = [
            (1, "g1".to_string()),
            (2, "g2".to_string()),
            (3, "g3".to_string()),
            (4, "g4".to_string()),
        ]
        .into_iter()
        .collect();

        let maintenant = crate::services::now_epoch();
        // Récente (< 7 jours) : fraîche. Ancienne (2020) : pas fraîche.
        assert!(est_frais(&database, DOCS_PREFIX, 1, maintenant));
        assert!(!est_frais(&database, DOCS_PREFIX, 2, maintenant));
        // Illisible, inconnu ou futur (changement d'horloge) : on resynchronise.
        assert!(!est_frais(&database, DOCS_PREFIX, 3, maintenant));
        assert!(!est_frais(&database, DOCS_PREFIX, 4, maintenant));
        assert!(!est_frais(&database, DOCS_PREFIX, 99, maintenant));

        let (gardes, ecartes) = filtrer_recents(&database, &liens, DOCS_PREFIX, false);
        assert_eq!(ecartes, 1);
        assert_eq!(gardes.len(), 3);
        assert!(!gardes.contains_key(&1));

        let (tous, ecartes_force) = filtrer_recents(&database, &liens, DOCS_PREFIX, true);
        assert_eq!(ecartes_force, 0);
        assert_eq!(tous.len(), 4);

        // marquer_fait horodate : la personne devient fraîche.
        marquer_fait(&database, DOCS_PREFIX, 2);
        assert!(est_frais(&database, DOCS_PREFIX, 2, crate::services::now_epoch()));

        std::fs::remove_dir_all(folder).unwrap();
    }
}
