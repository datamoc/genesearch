//! Archive de ce qui dépend d'une relation détachée. Sans elle, la clé
//! étrangère de `evidence` interdirait la suppression, les tables en
//! `ON DELETE CASCADE` perdraient leurs lignes, et une relation créée plus
//! tard avec le même numéro hériterait des preuves de l'ancienne.

use anyhow::{Context, Result};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Transaction, params, params_from_iter};
use serde_json::{Map, Value, json};

/// Tables où la référence peut être vidée : la ligne reste en place.
const DELIEES: [(&str, &str); 3] = [
    ("evidence", "relation_id"),
    ("suggestions_ia", "relation_id"),
    ("suggestions_ia", "union_relation_id"),
];
/// Tables supprimées en cascade : la ligne entière est archivée.
const COPIEES: [(&str, &str); 4] = [
    ("parentage_details", "relation_id"),
    ("union_details", "relation_id"),
    ("reading_targets", "relation_id"),
    ("reading_targets", "union_relation_id"),
];

/// Colonnes d'une table ; vide si elle est absente (bases anciennes).
fn colonnes(tx: &Transaction, table: &str) -> Result<Vec<String>> {
    Ok(tx
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn en_json(valeur: ValueRef) -> Value {
    match valeur {
        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        ValueRef::Integer(n) => json!(n),
        ValueRef::Real(x) => json!(x),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
    }
}

fn en_sql(valeur: &Value) -> Sql {
    match valeur {
        Value::Number(n) => n
            .as_i64()
            .map(Sql::Integer)
            .unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(t) => Sql::Text(t.clone()),
        _ => Sql::Null,
    }
}

fn identifiants(tx: &Transaction, requete: &str, relation: i64) -> Result<Vec<i64>> {
    Ok(tx
        .prepare(requete)?
        .query_map([relation], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Sort de la base tout ce qui dépend de `relation` et le rend en JSON.
pub fn archiver(tx: &Transaction, relation: i64) -> Result<Value> {
    let mut deliees = Map::new();
    for (table, colonne) in DELIEES {
        if colonnes(tx, table)?.is_empty() {
            continue;
        }
        let ids = identifiants(
            tx,
            &format!("SELECT id FROM {table} WHERE {colonne} = ?1"),
            relation,
        )?;
        tx.execute(
            &format!("UPDATE {table} SET {colonne} = NULL WHERE {colonne} = ?1"),
            [relation],
        )?;
        deliees.insert(format!("{table}.{colonne}"), json!(ids));
    }
    let mut copiees = Map::new();
    for (table, colonne) in COPIEES {
        let noms = colonnes(tx, table)?;
        if noms.is_empty() {
            continue;
        }
        let lignes: Vec<Value> = tx
            .prepare(&format!(
                "SELECT {} FROM {table} WHERE {colonne} = ?1",
                noms.join(", ")
            ))?
            .query_map([relation], |r| {
                let mut ligne = Map::new();
                for (i, nom) in noms.iter().enumerate() {
                    ligne.insert(nom.clone(), en_json(r.get_ref(i)?));
                }
                Ok(Value::Object(ligne))
            })?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            &format!("DELETE FROM {table} WHERE {colonne} = ?1"),
            [relation],
        )?;
        copiees.insert(format!("{table}.{colonne}"), json!(lignes));
    }
    // `claims` n'a pas de clé étrangère : un numéro négatif garde la trace du
    // lien d'origine sans pouvoir désigner une relation future.
    let affirmations = identifiants(
        tx,
        "SELECT id FROM claims WHERE subject_type = 'relation' AND subject_id = ?1",
        relation,
    )?;
    tx.execute(
        "UPDATE claims SET subject_id = -?1 WHERE subject_type = 'relation' AND subject_id = ?1",
        [relation],
    )?;
    Ok(json!({ "deliees": deliees, "copiees": copiees, "affirmations": affirmations }))
}

/// Remet en place ce qu'`archiver` a sorti, sur la relation `relation`. Les
/// archives d'avant cette fonction n'ont rien à restaurer.
pub fn restaurer(tx: &Transaction, archive: &Value, relation: i64) -> Result<()> {
    let ids = |valeur: &Value| -> Vec<i64> {
        valeur
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    };
    for (table, colonne) in DELIEES {
        for id in ids(&archive["deliees"][format!("{table}.{colonne}")]) {
            tx.execute(
                &format!("UPDATE {table} SET {colonne} = ?1 WHERE id = ?2 AND {colonne} IS NULL"),
                [relation, id],
            )?;
        }
    }
    for (table, colonne) in COPIEES {
        let lignes = archive["copiees"][format!("{table}.{colonne}")].as_array();
        for ligne in lignes.into_iter().flatten() {
            let mut ligne = ligne.as_object().context("archive illisible")?.clone();
            ligne.insert(colonne.to_string(), json!(relation));
            if table == "reading_targets" {
                let genre = if colonne == "relation_id" {
                    "relation"
                } else {
                    "union"
                };
                ligne.insert(
                    "target_key".to_string(),
                    json!(format!("{genre}:{relation}")),
                );
                ligne.remove("id"); // référencé nulle part, peut avoir été repris
            }
            // Seuls des noms de colonnes lus dans le schéma entrent dans la requête.
            let noms: Vec<String> = colonnes(tx, table)?
                .into_iter()
                .filter(|nom| ligne.contains_key(nom))
                .collect();
            let marques = vec!["?"; noms.len()].join(", ");
            tx.execute(
                &format!(
                    "INSERT OR IGNORE INTO {table} ({}) VALUES ({marques})",
                    noms.join(", ")
                ),
                params_from_iter(noms.iter().map(|nom| en_sql(&ligne[nom]))),
            )?;
        }
    }
    for id in ids(&archive["affirmations"]) {
        tx.execute(
            "UPDATE claims SET subject_id = ?1 WHERE id = ?2 AND subject_type = 'relation' AND subject_id < 0",
            params![relation, id],
        )?;
    }
    Ok(())
}
