#![allow(dead_code)]

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::Value;

use crate::filae::{Client, Failure, may_be_sent};
use crate::{
    model::{PersonId, Tree},
    services::{today_iso, validate_database},
};

use super::Document;
use super::media::{ResolvedImage, act_key, filae_has_image, media_key, page_key};
use super::progression::log_research;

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
#[allow(clippy::too_many_arguments)] // Each argument is one field sent to Filae.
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
        .upload_media(
            remote_id,
            linked_event_id,
            false,
            &filename,
            content_type,
            &bytes,
        )
        .map_err(|failure| anyhow!(failure.to_string()))?;
    let input_id = answer["items"][0]["inputId"].as_str().unwrap_or("?");
    log_research(
        db_path,
        &format!("n° {person}, document"),
        &format!("base → Filae : {filename} envoyé (inputId {input_id})"),
    )?;
    Ok(answer)
}

/// The documents attached to one person: `tree/media/by-person`, paged.
pub(crate) fn list_media(client: &mut Client, person_guid: &str) -> Result<Vec<Value>, Failure> {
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

pub(crate) fn text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value[*key].as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The document one item of the media list describes. Keys validated on a
/// real `tree/media/by-person` response captured on 2026-12-31
/// (tmp/media_ambroise.json) : `mediaGuid`, `title`, `description`,
/// `mediaUrl`, `fileName`. A « Releve » item carries no image at all.
pub(crate) fn document_of(value: &Value) -> Option<Document> {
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
        &[
            "mediaUrl",
            "imageUrl",
            "url",
            "fileUrl",
            "thumbnailFileName",
        ],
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

/// A file name of the form `aaaabbbb_Decès_TRIN_Gabrielle.jpg`: the short
/// remote id keeps two documents of the same title apart.
pub(crate) fn file_name(document: &Document) -> String {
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

pub(crate) fn mime_type(filename: &str) -> Option<&'static str> {
    match filename.rsplit('.').next() {
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("png") => Some("image/png"),
        Some("pdf") => Some("application/pdf"),
        _ => None,
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes the image on disk and records it: a `sources` row (with the local
/// file and the act reference when known), a `media` row (with its SHA-256),
/// the `media_people` link, the identity parameters that dedup the next runs
/// (`filae.media.<guid>`, `filae.page.<pageId>`, `filae.acte.<acteId>`), and
/// one `research_log` line.
#[allow(clippy::too_many_arguments)] // Each argument is one field sent to Filae.
pub(crate) fn store_document(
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
        params![source, stored_text, filename, sha256, mime_type(&filename)],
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
