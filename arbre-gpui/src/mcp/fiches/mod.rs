//! Fiches détaillées en lecture seule : affirmations, lectures et sources.
//! Les textes sont retournés sans troncature ; les tables optionnelles des
//! anciennes bases sont traversées sans erreur si elles sont absentes.

pub mod coherence;
pub mod sources;

use std::path::Path;

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::mcp::tools::connect;

pub(super) fn table_presente(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Accepte `id` ou son alias métier, mais jamais les deux à la fois.
pub(super) fn id_unique(args: &Option<JsonObject>, principal: &str, alias: &str) -> Result<i64> {
    let premier = args
        .as_ref()
        .and_then(|a| a.get(principal))
        .and_then(Value::as_i64);
    let second = args
        .as_ref()
        .and_then(|a| a.get(alias))
        .and_then(Value::as_i64);
    match (premier, second) {
        (Some(id), None) | (None, Some(id)) if id > 0 => Ok(id),
        (Some(_), Some(_)) => {
            bail!("fournir exactement un des deux identifiants : {principal} ou {alias}")
        }
        _ => bail!("paramètre entier requis : {principal} ou {alias}"),
    }
}

/// Lecture complète, avec sa source. Les colonnes sont celles du schéma
/// courant ; une source supprimée ne fait pas échouer la lecture.
pub(super) fn lecture_json(conn: &Connection, id: i64) -> Result<Value> {
    let ligne = conn
        .query_row(
            "SELECT r.id, r.source_id, r.locator_type, r.locator_value, r.region,
                    r.transcription, r.translation, r.observation, r.reader, r.read_at,
                    r.supersedes, s.label
             FROM readings r LEFT JOIN sources s ON s.id = r.source_id
             WHERE r.id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                ))
            },
        )
        .optional()?
        .with_context(|| format!("lecture introuvable : #{id}"))?;
    Ok(json!({
        "id": ligne.0,
        "source_id": ligne.1,
        "source": { "id": ligne.1, "label": ligne.11 },
        "type_localisation": ligne.2,
        "localisation": ligne.3,
        "region": ligne.4,
        "transcription": ligne.5,
        "traduction": ligne.6,
        "observation": ligne.7,
        "lecteur": ligne.8,
        "lue_le": ligne.9,
        "remplace": ligne.10,
    }))
}

pub(super) fn personnes_liees(conn: &Connection, reading_id: i64) -> Result<Vec<Value>> {
    if !table_presente(conn, "reading_targets") {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT rt.person_id, p.full_name, rt.target_key, rt.field_name
         FROM reading_targets rt JOIN persons p ON p.id = rt.person_id
         WHERE rt.reading_id = ?1 ORDER BY rt.id",
    )?;
    Ok(statement
        .query_map([reading_id], |row| {
            Ok(json!({
                "personne_id": row.get::<_, i64>(0)?,
                "nom": row.get::<_, String>(1)?,
                "target_key": row.get::<_, String>(2)?,
                "champ": row.get::<_, String>(3)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) fn affirmations_lecture(conn: &Connection, reading_id: i64) -> Result<Vec<Value>> {
    if !table_presente(conn, "claim_readings") {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT c.id, c.proposition, c.status, c.certainty, cr.stance, cr.note
         FROM claim_readings cr JOIN claims c ON c.id = cr.claim_id
         WHERE cr.reading_id = ?1 ORDER BY c.id",
    )?;
    Ok(statement
        .query_map([reading_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "proposition": row.get::<_, String>(1)?,
                "statut": row.get::<_, String>(2)?,
                "certitude": row.get::<_, Option<String>>(3)?,
                "stance": row.get::<_, String>(4)?,
                "note_lien": row.get::<_, Option<String>>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn lectures_affirmation(conn: &Connection, claim_id: i64) -> Result<Vec<Value>> {
    if !table_presente(conn, "claim_readings") {
        return Ok(Vec::new());
    }
    let liens: Vec<(i64, String, Option<String>)> = conn
        .prepare(
            "SELECT reading_id, stance, note FROM claim_readings WHERE claim_id = ?1 ORDER BY id",
        )?
        .query_map([claim_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut resultat = Vec::new();
    for (reading_id, stance, note) in liens {
        let mut lecture = lecture_json(conn, reading_id)?;
        lecture["stance"] = json!(stance);
        lecture["note_lien"] = json!(note);
        resultat.push(lecture);
    }
    Ok(resultat)
}

fn sujet_json(conn: &Connection, type_sujet: &str, id: i64) -> Value {
    match type_sujet {
        "person" => conn
            .query_row("SELECT full_name FROM persons WHERE id = ?1", [id], |row| {
                Ok(json!({ "id": id, "nom": row.get::<_, String>(0)? }))
            })
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({ "id": id })),
        "event" => conn
            .query_row(
                "SELECT kind, date, place FROM events WHERE id = ?1",
                [id],
                |row| {
                    Ok(json!({
                        "id": id,
                        "type": row.get::<_, String>(0)?,
                        "date": row.get::<_, Option<String>>(1)?,
                        "lieu": row.get::<_, Option<String>>(2)?,
                    }))
                },
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({ "id": id })),
        "relation" => conn
            .query_row("SELECT kind FROM relations WHERE id = ?1", [id], |row| {
                Ok(json!({ "id": id, "type": row.get::<_, String>(0)? }))
            })
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({ "id": id })),
        _ => json!({ "id": id }),
    }
}

/// Affirmation complète : proposition et notes sans troncature, sujet et
/// lectures liées avec leur stance (supports/contradicts/neutral).
pub fn get_affirmation(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let id = id_unique(args, "id", "affirmation_id")?;
    let conn = connect(db)?;
    let ligne = conn
        .query_row(
            "SELECT id, subject_type, subject_id, proposition, status, certainty,
                    created_by, created_at, supersedes, notes
             FROM claims WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                ))
            },
        )
        .optional()?
        .with_context(|| format!("affirmation introuvable : #{id}"))?;
    let lectures = lectures_affirmation(&conn, id)?;
    Ok(json!({
        "id": id,
        "sujet": sujet_json(&conn, &ligne.0, ligne.1),
        "proposition": ligne.2,
        "statut": ligne.3,
        "certitude": ligne.4,
        "created_by": ligne.5,
        "created_at": ligne.6,
        "remplace": ligne.7,
        "notes": ligne.8,
        "nb_lectures": lectures.len(),
        "lectures": lectures,
    }))
}

/// Lecture complète : transcription, observation, personnes liées, affirmations
/// et lecture remplacée ou remplaçante.
pub fn get_lecture(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let id = id_unique(args, "id", "lecture_id")?;
    let conn = connect(db)?;
    let mut lecture = lecture_json(&conn, id)?;
    lecture["personnes_liees"] = json!(personnes_liees(&conn, id)?);
    lecture["affirmations_liees"] = json!(affirmations_lecture(&conn, id)?);
    if let Some(ancien) = lecture["remplace"].as_i64() {
        lecture["lecture_remplacee"] = json!(lecture_json(&conn, ancien)?);
    }
    let remplacantes: Vec<i64> = if table_presente(&conn, "readings") {
        conn.prepare("SELECT id FROM readings WHERE supersedes = ?1 ORDER BY id")?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    } else {
        Vec::new()
    };
    lecture["lectures_remplaçantes"] = json!(
        remplacantes
            .into_iter()
            .map(|id| lecture_json(&conn, id))
            .collect::<Result<Vec<_>>>()?
    );
    Ok(lecture)
}

#[cfg(test)]
#[path = "../fiches_tests.rs"]
mod tests;
