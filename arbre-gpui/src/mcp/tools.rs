//! Outils MCP de lecture seule sur la base SQLite.
//!
//! Chaque outil ouvre la base en `READ_ONLY` (via `model::connect_read_only`),
//! utilise des requêtes paramétrées, valide et borne ses entrées (textes
//! limités à `MAX_TEXT` caractères, limites de lignes bornées) et échappe les
//! métacaractères LIKE. Aucune écriture n'est possible : le flag SQLite
//! `SQLITE_OPEN_READ_ONLY` l'interdit structurellement.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::model;

/// Borne haute des limites de lignes demandées par un client.
pub const MAX_LIMIT: i64 = 100;
/// Longueur maximale d'un paramètre texte.
pub const MAX_TEXT: usize = 200;

pub(crate) fn connect(db: &Path) -> Result<Connection> {
    model::connect_read_only(db)
        .with_context(|| format!("ouverture en lecture seule de {}", db.display()))
}

/// Valide un paramètre texte : non vide, borné en longueur.
pub(crate) fn clean_text(raw: &str) -> Result<String> {
    let text = raw.trim();
    if text.is_empty() {
        bail!("paramètre texte vide");
    }
    if text.chars().count() > MAX_TEXT {
        bail!("paramètre texte trop long (max {MAX_TEXT} caractères)");
    }
    Ok(text.to_string())
}

/// Motif LIKE avec métacaractères échappés (`%`, `_`, `\`).
fn like_pattern(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

pub(crate) fn text_arg(args: &Option<JsonObject>, key: &str) -> Result<String> {
    let raw = args
        .as_ref()
        .and_then(|args| args.get(key))
        .and_then(Value::as_str)
        .with_context(|| format!("paramètre texte requis : {key}"))?;
    clean_text(raw)
}

pub(crate) fn id_arg(args: &Option<JsonObject>, key: &str) -> Result<i64> {
    args.as_ref()
        .and_then(|args| args.get(key))
        .and_then(Value::as_i64)
        .with_context(|| format!("paramètre entier requis : {key}"))
}

pub(crate) fn limit_arg(args: &Option<JsonObject>, key: &str, default: i64) -> Result<i64> {
    let raw = match args.as_ref().and_then(|args| args.get(key)) {
        None => return Ok(default),
        Some(value) => value
            .as_i64()
            .with_context(|| format!("paramètre {key} entier requis"))?,
    };
    Ok(raw.clamp(1, MAX_LIMIT))
}

fn count(conn: &Connection, table: &str) -> i64 {
    // `table` est toujours une constante du code, jamais une entrée client.
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
        .unwrap_or(0)
}

/// Comptes par table de la base.
pub fn base_stats(db: &Path, _args: &Option<JsonObject>) -> Result<Value> {
    let conn = connect(db)?;
    Ok(json!({
        "personnes": count(&conn, "persons"),
        "evenements": count(&conn, "events"),
        "relations": count(&conn, "relations"),
        "lieux": count(&conn, "places"),
        "sources": count(&conn, "sources"),
        "medias": count(&conn, "media"),
        "lectures": count(&conn, "readings"),
        "affirmations": count(&conn, "claims"),
        "preuves": count(&conn, "evidence"),
        "journal_recherche": count(&conn, "research_log"),
    }))
}

/// Recherche de personnes par fragment de nom.
pub fn search_persons(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let nom = text_arg(args, "nom")?;
    let limite = limit_arg(args, "limite", 20)?;
    let conn = connect(db)?;
    let motif = like_pattern(&nom);
    let mut statement = conn.prepare(
        "SELECT id, full_name, given_names, surname
         FROM persons
         WHERE full_name LIKE ?1 ESCAPE '\\'
            OR COALESCE(surname, '') LIKE ?1 ESCAPE '\\'
            OR COALESCE(given_names, '') LIKE ?1 ESCAPE '\\'
         ORDER BY surname, given_names, id
         LIMIT ?2",
    )?;
    let personnes = statement
        .query_map(params![motif, limite], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "nom_complet": row.get::<_, String>(1)?,
                "prenoms": row.get::<_, Option<String>>(2)?,
                "nom": row.get::<_, Option<String>>(3)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({ "personnes": personnes, "limite": limite }))
}

/// Fiche complète d'une personne : identité, événements, relations.
pub fn get_person(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let id = id_arg(args, "id")?;
    let conn = connect(db)?;
    let personne = conn
        .query_row(
            "SELECT id, full_name, given_names, surname, birth_name, sex, notes
             FROM persons WHERE id = ?1",
            params![id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "nom_complet": row.get::<_, String>(1)?,
                    "prenoms": row.get::<_, Option<String>>(2)?,
                    "nom": row.get::<_, Option<String>>(3)?,
                    "nom_naissance": row.get::<_, Option<String>>(4)?,
                    "sexe": row.get::<_, Option<String>>(5)?,
                    "notes": row.get::<_, Option<String>>(6)?,
                }))
            },
        )
        .optional()?
        .with_context(|| format!("personne {id} introuvable"))?;
    let mut statement = conn.prepare(
        "SELECT id, kind, date, place, details FROM events
         WHERE person_id = ?1 ORDER BY COALESCE(date, ''), id",
    )?;
    let evenements = statement
        .query_map(params![id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "type": row.get::<_, String>(1)?,
                "date": row.get::<_, Option<String>>(2)?,
                "lieu": row.get::<_, Option<String>>(3)?,
                "details": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement = conn.prepare(
        "SELECT r.id, r.kind, r.person_a, r.person_b,
                COALESCE(pa.full_name, ''), COALESCE(pb.full_name, '')
         FROM relations r
         LEFT JOIN persons pa ON pa.id = r.person_a
         LEFT JOIN persons pb ON pb.id = r.person_b
         WHERE r.person_a = ?1 OR r.person_b = ?1
         ORDER BY r.id",
    )?;
    let relations = statement
        .query_map(params![id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "type": row.get::<_, String>(1)?,
                "personne_a": row.get::<_, i64>(2)?,
                "personne_b": row.get::<_, i64>(3)?,
                "nom_a": row.get::<_, String>(4)?,
                "nom_b": row.get::<_, String>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "personne": personne,
        "evenements": evenements,
        "relations": relations,
    }))
}

/// Recherche plein texte (index FTS5 `recherche_fts` s'il existe).
pub fn search_full_text(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let requete = text_arg(args, "requete")?;
    let limite = limit_arg(args, "limite", 20)?;
    let hits =
        model::search_full_text(db, &requete, limite as usize).context("recherche plein texte")?;
    let resultats: Vec<Value> = hits
        .iter()
        .map(|hit| {
            json!({
                "type": hit.kind,
                "id": hit.id,
                "personne_id": hit.person_id,
                "titre": hit.title,
                "lieux": hit.places,
            })
        })
        .collect();
    Ok(json!({ "resultats": resultats, "limite": limite }))
}

/// Événements survenant dans un lieu (fragment de nom de lieu).
pub fn list_events_at_place(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let lieu = text_arg(args, "lieu")?;
    let limite = limit_arg(args, "limite", 50)?;
    let conn = connect(db)?;
    let motif = like_pattern(&lieu);
    let mut statement = conn.prepare(
        "SELECT e.id, e.person_id, p.full_name, e.kind, e.date, e.place
         FROM events e JOIN persons p ON p.id = e.person_id
         WHERE COALESCE(e.place, '') LIKE ?1 ESCAPE '\\'
         ORDER BY COALESCE(e.date, ''), e.id
         LIMIT ?2",
    )?;
    let evenements = statement
        .query_map(params![motif, limite], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "personne_id": row.get::<_, i64>(1)?,
                "personne": row.get::<_, String>(2)?,
                "type": row.get::<_, String>(3)?,
                "date": row.get::<_, Option<String>>(4)?,
                "lieu": row.get::<_, Option<String>>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({ "evenements": evenements, "limite": limite }))
}

/// Notice d'une source par identifiant.
pub fn get_source(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let id = id_arg(args, "id")?;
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
    Ok(json!({ "source": source }))
}

/// Recherche dans le journal de recherche (query / result).
pub fn search_research_log(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let texte = text_arg(args, "texte")?;
    let limite = limit_arg(args, "limite", 20)?;
    let conn = connect(db)?;
    let motif = like_pattern(&texte);
    let mut statement = conn.prepare(
        "SELECT id, searched_on, query, result, next_step
         FROM research_log
         WHERE query LIKE ?1 ESCAPE '\\' OR result LIKE ?1 ESCAPE '\\'
         ORDER BY id DESC
         LIMIT ?2",
    )?;
    let entrees = statement
        .query_map(params![motif, limite], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "date": row.get::<_, Option<String>>(1)?,
                "requete": row.get::<_, String>(2)?,
                "resultat": row.get::<_, String>(3)?,
                "prochaine_etape": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({ "entrees": entrees, "limite": limite }))
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
