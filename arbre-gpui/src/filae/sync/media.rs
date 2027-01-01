#![allow(dead_code)]

use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::filae::{
    Client, Failure, Line, compare, log_change, may_be_sent, prepare_change, read_sheet, words,
    write_event,
};
use crate::model::{PersonId, Tree};

use super::Document;
use super::envoi::{document_of, list_media, send_document};
use super::progression::log_research;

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
    ensure!(
        !person_guid.is_empty(),
        "personGuid absent de la réponse Filae"
    );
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
///
/// 1. porte vie privée (`may_be_sent`) ; 2. lecture des métadonnées du média ;
/// 3. le média doit appartenir à la personne liée (propriétaire `personGuid`
///    ou `linkedPersonGuid`) ; 4. les événements déjà liés sont conservés, plus
///    l'équivalent distant de l'événement local demandé le cas échéant ;
/// 5. `add_media` ; 6. ligne `research_log` (audit choisi : droit permanent +
///    audit, pas de modale par envoi).
///
/// Ne téléverse aucune image et ne crée
/// aucun événement. Retourne un message lisible pour le job.
#[allow(clippy::too_many_arguments)] // Each argument is one field sent to Filae.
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
    send_document(
        client,
        db_path,
        tree,
        person,
        remote_id,
        file_path,
        Some(event_id),
        false,
    )
}

/// A page resolved through the viewer chain: what identifies it in the base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedImage {
    /// Chemin IIP de l'image (pour `get_act_image`).
    pub(crate) image: String,
    /// `pageId` Filae de la page résolue.
    pub(crate) page_id: String,
    /// `civilRecordRef` de l'acte (référence lisible, ex. cote ; peut être vide).
    pub(crate) act_ref: String,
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
pub(crate) fn resolve_iip_image(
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
        act_ref: act["civilRecordRef"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    }))
}

pub(crate) fn media_key(remote_id: &str) -> String {
    format!("filae.media.{remote_id}")
}

pub(crate) fn page_key(page_id: &str) -> String {
    format!("filae.page.{page_id}")
}

pub(crate) fn act_key(act_id: &str) -> String {
    format!("filae.acte.{act_id}")
}

pub(crate) fn open_readonly(db_path: &Path) -> Result<Connection> {
    Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Impossible d’ouvrir {} en lecture", db_path.display()))
}

/// La table existe-t-elle dans la base ?
pub(crate) fn table_exists(connection: &Connection, name: &str) -> Result<bool> {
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
pub(crate) fn param_value(connection: &Connection, key: &str) -> Result<Option<String>> {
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
pub(crate) fn is_fatal(failure: &Failure) -> bool {
    matches!(
        failure,
        Failure::Stopped(_) | Failure::SignedOut | Failure::Control(_)
    )
}

/// The local media a previous run synced for this document, if any.
pub(crate) fn synced_media_id(db_path: &Path, remote_id: &str) -> Result<Option<i64>> {
    let connection = open_readonly(db_path)?;
    Ok(param_value(&connection, &media_key(remote_id))?.and_then(|v| v.parse().ok()))
}

/// Unicité, couche 2 : la page (`filae.page.<pageId>`) ou l'acte
/// (`filae.acte.<acteId>`) est-il déjà connu de la base ? Vérifié après la
/// résolution (métadonnées seulement) et AVANT tout transfert d'image.
pub(crate) fn identity_known(
    db_path: &Path,
    document: &Document,
    resolved: &ResolvedImage,
) -> Result<bool> {
    let connection = open_readonly(db_path)?;
    if param_value(&connection, &page_key(&resolved.page_id))?.is_some() {
        return Ok(true);
    }
    if let Some(act_id) = document.act_id.as_deref()
        && param_value(&connection, &act_key(act_id))?.is_some()
    {
        return Ok(true);
    }
    Ok(false)
}

/// Unicité, couche 3 : le contenu (sha256) existe-t-il déjà dans `media` ?
/// Filet de sécurité après transfert : les images importées manuellement sans
/// identité enregistrée ne peuvent être détectées qu'a posteriori.
pub(crate) fn content_known(db_path: &Path, sha256: &str) -> Result<bool> {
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
