//! Annulation précise d'une suppression, d'une fusion ou d'une modification,
//! sans recopier la base.
//!
//! `suivre` pose des déclencheurs temporaires qui notent chaque ligne touchée
//! avant et après, cascades comprises ; `enregistrer` garde ces lignes dans
//! `ecritures_annulables` ; `annuler` les remet en place, en refusant si l'une
//! d'elles a changé depuis.

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::filae;
use crate::services;

/// Une ligne touchée. `avant` et `apres` sont les colonnes en JSON, telles
/// qu'écrites par SQLite : leur texte sert aussi à comparer.
#[derive(Debug, Serialize, Deserialize)]
struct Changement {
    table: String,
    ligne: i64,
    avant: Option<String>,
    apres: Option<String>,
}

struct Table {
    nom: String,
    colonnes: Vec<String>,
}

impl Table {
    /// `json_object('id', OLD."id", …)` pour un préfixe `OLD.`, `NEW.` ou vide.
    fn json(&self, prefixe: &str) -> String {
        let paires: Vec<String> = self
            .colonnes
            .iter()
            .map(|c| format!("'{c}', {prefixe}\"{c}\""))
            .collect();
        format!("json_object({})", paires.join(", "))
    }

    /// Valeurs des colonnes relues dans le JSON passé en `?1`.
    fn valeurs(&self) -> Vec<String> {
        self.colonnes
            .iter()
            .map(|c| format!("json_extract(?1, '$.\"{c}\"')"))
            .collect()
    }
}

/// Tables ordinaires de la base : ni vues, ni index de recherche (tenus à jour
/// par leurs propres déclencheurs), ni tables internes.
fn tables(tx: &Transaction) -> Result<Vec<Table>> {
    let noms: Vec<String> = tx
        .prepare(
            "SELECT name FROM pragma_table_list
             WHERE schema = 'main' AND type = 'table' AND wr = 0
               AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name <> 'ecritures_annulables'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    noms.into_iter()
        .map(|nom| {
            let colonnes = tx
                .prepare("SELECT name FROM pragma_table_info(?1)")?
                .query_map([&nom], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Table { nom, colonnes })
        })
        .collect()
}

/// Commence à noter les lignes touchées. Les déclencheurs sont temporaires :
/// ils disparaissent avec la connexion.
pub fn suivre(tx: &Transaction) -> Result<()> {
    let mut sql = String::from(
        "CREATE TEMP TABLE suivi (ordre INTEGER PRIMARY KEY, nom TEXT, ligne INTEGER, avant TEXT, apres TEXT);",
    );
    for table in tables(tx)? {
        let nom = &table.nom;
        let (avant, apres) = (table.json("OLD."), table.json("NEW."));
        for (action, ligne, avant, apres) in [
            ("INSERT", "NEW", "NULL", apres.as_str()),
            ("UPDATE", "NEW", avant.as_str(), apres.as_str()),
            ("DELETE", "OLD", avant.as_str(), "NULL"),
        ] {
            sql.push_str(&format!(
                "CREATE TEMP TRIGGER \"suivi_{nom}_{action}\" AFTER {action} ON main.\"{nom}\" BEGIN
                   INSERT INTO suivi (nom, ligne, avant, apres) VALUES ('{nom}', {ligne}.rowid, {avant}, {apres});
                 END;"
            ));
        }
    }
    tx.execute_batch(&sql).context("suivi des lignes modifiées")
}

/// Garde les lignes notées depuis `suivre` ; rend le numéro à annuler.
pub fn enregistrer(tx: &Transaction, outil: &str) -> Result<i64> {
    let changements: Vec<Changement> = tx
        .prepare("SELECT nom, ligne, avant, apres FROM suivi ORDER BY ordre")?
        .query_map([], |r| {
            Ok(Changement {
                table: r.get(0)?,
                ligne: r.get(1)?,
                avant: r.get(2)?,
                apres: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ecritures_annulables (
           id INTEGER PRIMARY KEY, faite_le TEXT NOT NULL, outil TEXT NOT NULL,
           changements TEXT NOT NULL, annulee_le TEXT);",
    )?;
    tx.execute(
        "INSERT INTO ecritures_annulables (faite_le, outil, changements) VALUES (?1, ?2, ?3)",
        params![
            services::today_iso(),
            outil,
            serde_json::to_string(&changements)?
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Remet en place les lignes de l'écriture `id` ; rend l'outil annulé et le
/// nombre de lignes. Toute erreur annule la transaction : jamais à moitié.
pub fn annuler(tx: &Transaction, id: i64) -> Result<(String, usize)> {
    let connue = tx
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE name = 'ecritures_annulables'",
            [],
            |_| Ok(()),
        )
        .optional()?;
    ensure!(
        connue.is_some(),
        "aucune écriture annulable dans cette base"
    );
    let (outil, changements, annulee): (String, String, Option<String>) = tx
        .query_row(
            "SELECT outil, changements, annulee_le FROM ecritures_annulables WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("écriture annulable introuvable : #{id}"))?;
    ensure!(annulee.is_none(), "écriture #{id} déjà annulée");
    let changements: Vec<Changement> =
        serde_json::from_str(&changements).context("archive de l'écriture illisible")?;

    // Une ligne peut revenir avant celle qu'elle référence : contrôle au commit.
    tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
    let tables = tables(tx)?;
    for changement in changements.iter().rev() {
        let table = tables
            .iter()
            .find(|t| t.nom == changement.table)
            .with_context(|| format!("table disparue : {}", changement.table))?;
        let remises = remettre(tx, table, changement).with_context(|| {
            format!(
                "annulation impossible : {} #{}",
                changement.table, changement.ligne
            )
        })?;
        ensure!(
            remises == 1,
            "annulation refusée : {} #{} a changé depuis ; rien n'est modifié",
            changement.table,
            changement.ligne
        );
    }
    verifier_liens_filae(tx)?;
    tx.execute(
        "UPDATE ecritures_annulables SET annulee_le = ?2 WHERE id = ?1",
        params![id, services::today_iso()],
    )?;
    Ok((outil, changements.len()))
}

/// Une fiche Filae ne désigne qu'une personne : elle a pu être reliée à une
/// autre depuis l'écriture qu'on annule.
fn verifier_liens_filae(tx: &Transaction) -> Result<()> {
    if !tables(tx)?.iter().any(|t| t.nom == "parametres") {
        return Ok(());
    }
    let partagee: Option<String> = tx
        .query_row(
            "SELECT valeur FROM parametres WHERE cle LIKE ?1 || '%'
             GROUP BY lower(valeur) HAVING COUNT(*) > 1 LIMIT 1",
            [filae::LINK_PREFIX],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(fiche) = partagee {
        bail!(
            "annulation refusée : la fiche Filae {fiche} est maintenant reliée à une autre personne"
        );
    }
    Ok(())
}

/// Défait un changement ; 0 si la ligne n'est plus dans l'état laissé.
fn remettre(tx: &Transaction, table: &Table, changement: &Changement) -> Result<usize> {
    let nom = &table.nom;
    let actuel = table.json("");
    let ligne = changement.ligne;
    let nombre = match (&changement.avant, &changement.apres) {
        (Some(avant), Some(apres)) => {
            let affectations: Vec<String> = table
                .colonnes
                .iter()
                .zip(table.valeurs())
                .map(|(colonne, valeur)| format!("\"{colonne}\" = {valeur}"))
                .collect();
            tx.execute(
                &format!(
                    "UPDATE \"{nom}\" SET {} WHERE rowid = ?2 AND {actuel} = ?3",
                    affectations.join(", ")
                ),
                params![avant, ligne, apres],
            )?
        }
        (Some(avant), None) => {
            // Un numéro repris entre-temps par une autre ligne : refus.
            tx.execute(
                &format!(
                    "INSERT INTO \"{nom}\" (rowid, \"{}\") SELECT ?2, {}
                     WHERE NOT EXISTS (SELECT 1 FROM \"{nom}\" WHERE rowid = ?2)",
                    table.colonnes.join("\", \""),
                    table.valeurs().join(", ")
                ),
                params![avant, ligne],
            )?
        }
        (None, Some(apres)) => tx.execute(
            &format!("DELETE FROM \"{nom}\" WHERE rowid = ?1 AND {actuel} = ?2"),
            params![ligne, apres],
        )?,
        (None, None) => 0,
    };
    Ok(nombre)
}
