//! Source enrichie : notice, lectures, affirmations et images.

use std::path::Path;

use anyhow::{Context, Result};
use rmcp::model::JsonObject;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::{id_unique, lecture_json, personnes_liees, table_presente};
use crate::mcp::tools::connect;

fn affirmations_source(conn: &rusqlite::Connection, source_id: i64) -> Result<Vec<Value>> {
    if !table_presente(conn, "claim_readings") {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT DISTINCT c.id, c.subject_type, c.subject_id, c.proposition,
                c.status, c.certainty, c.notes
         FROM claims c
         JOIN claim_readings cr ON cr.claim_id = c.id
         JOIN readings r ON r.id = cr.reading_id
         WHERE r.source_id = ?1 ORDER BY c.id",
    )?;
    Ok(statement
        .query_map([source_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "sujet_type": row.get::<_, String>(1)?,
                "sujet_id": row.get::<_, i64>(2)?,
                "proposition": row.get::<_, String>(3)?,
                "statut": row.get::<_, String>(4)?,
                "certitude": row.get::<_, Option<String>>(5)?,
                "notes": row.get::<_, Option<String>>(6)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn images_source(conn: &rusqlite::Connection, source_id: i64) -> Result<Vec<Value>> {
    if !table_presente(conn, "media") {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT id, filename, original_filename, sha256, media_type, mime_type, notes
         FROM media WHERE source_id = ?1 ORDER BY id",
    )?;
    Ok(statement
        .query_map([source_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "fichier": row.get::<_, String>(1)?,
                "nom_original": row.get::<_, Option<String>>(2)?,
                "sha256": row.get::<_, Option<String>>(3)?,
                "type": row.get::<_, String>(4)?,
                "mime_type": row.get::<_, Option<String>>(5)?,
                "notes": row.get::<_, Option<String>>(6)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Notice de source enrichie : ses lectures complètes, ses affirmations et
/// ses images/médias. Les fichiers `local_file` de la notice sont aussi
/// retournés séparément, car ils ne sont pas toujours des lignes `media`.
pub fn get_source(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let id = id_unique(args, "id", "source_id")?;
    let conn = connect(db)?;
    let source = conn
        .query_row(
            "SELECT id, label, url, reference, local_file, consulted, published
             FROM sources WHERE id = ?1",
            params![id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "label": row.get::<_, String>(1)?,
                    "url": row.get::<_, Option<String>>(2)?,
                    "reference": row.get::<_, Option<String>>(3)?,
                    "fichier_local": row.get::<_, Option<String>>(4)?,
                    "consultee": row.get::<_, Option<String>>(5)?,
                    "publiee": row.get::<_, i64>(6)?,
                }))
            },
        )
        .optional()?
        .with_context(|| format!("source {id} introuvable"))?;

    let ids_lectures: Vec<i64> = if table_presente(&conn, "readings") {
        conn.prepare("SELECT id FROM readings WHERE source_id = ?1 ORDER BY id")?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    } else {
        Vec::new()
    };
    let mut lectures = Vec::new();
    for lecture_id in ids_lectures {
        let mut lecture = lecture_json(&conn, lecture_id)?;
        lecture["personnes_liees"] = json!(personnes_liees(&conn, lecture_id)?);
        lectures.push(lecture);
    }
    let affirmations = affirmations_source(&conn, id)?;
    let images = images_source(&conn, id)?;
    let fichiers_locaux: Vec<String> = source["fichier_local"]
        .as_str()
        .unwrap_or_default()
        .split(';')
        .map(str::trim)
        .filter(|fichier| !fichier.is_empty())
        .map(str::to_string)
        .collect();
    Ok(json!({
        "source": source,
        "nb_lectures": lectures.len(),
        "lectures": lectures,
        "nb_affirmations": affirmations.len(),
        "affirmations": affirmations,
        "nb_images": images.len(),
        "images": images,
        "nb_fichiers_locaux": fichiers_locaux.len(),
        "fichiers_locaux": fichiers_locaux,
    }))
}
