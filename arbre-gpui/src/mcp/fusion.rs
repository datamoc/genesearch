//! Fusion de deux personnes et suppressions (personne, événement) pour les
//! outils MCP d'édition. Les clés étrangères sont actives, certaines en
//! `ON DELETE CASCADE` : pour ne rien perdre ni bloquer, toutes les tables qui référencent une personne, un événement ou une relation sont
//! listées ici et mises à jour avant la suppression. Les tables absentes (bases
//! anciennes ou de test) sont ignorées. Ces opérations se
//! défont par `annuler_ecriture` (voir `annulation.rs`).

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::filae::{self, sync};
use crate::mcp::ecriture::verifier_existence;
use crate::mcp::graphe::Graphe;

/// (table, colonne) pointant vers `persons.id`.
const REFS_PERSONNE: [(&str, &str); 5] = [
    ("events", "person_id"),
    ("questions", "subject_person_id"),
    ("reading_targets", "person_id"),
    ("suggestions_ia", "person_id"),
    ("person_places", "person_id"),
];
/// Liaisons à clé composite : un doublon est écarté plutôt que fusionné.
const LIAISONS_PERSONNE: [(&str, &str); 1] = [("media_people", "person_id")];
/// Tables dépendantes d'un événement : découvertes via les clés étrangères
/// déclarées dans la base, pour couvrir aussi les anciennes tables comme
/// `evidence` sans liste codée en dur.
const REFS_RELATION: [(&str, &str); 6] = [
    ("evidence", "relation_id"),
    ("reading_targets", "relation_id"),
    ("reading_targets", "union_relation_id"),
    ("suggestions_ia", "relation_id"),
    ("union_details", "relation_id"),
    ("parentage_details", "relation_id"),
];

fn table_presente(tx: &Transaction, table: &str) -> bool {
    tx.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Reporte `colonne = de` vers `colonne = vers` (table connue du code).
fn reporter(
    tx: &Transaction,
    table: &str,
    colonne: &str,
    de: i64,
    vers: i64,
    ecarter_doublons: bool,
) -> Result<()> {
    if !table_presente(tx, table) {
        return Ok(());
    }
    // Une contrainte de `reading_targets` lie la clé texte à la colonne.
    let cle = match (table, colonne) {
        ("reading_targets", "person_id") => ", target_key = 'person:' || ?2",
        ("reading_targets", "relation_id") => ", target_key = 'relation:' || ?2",
        ("reading_targets", "union_relation_id") => ", target_key = 'union:' || ?2",
        _ => "",
    };
    tx.execute(
        &format!("UPDATE OR IGNORE {table} SET {colonne} = ?2{cle} WHERE {colonne} = ?1"),
        params![de, vers],
    )?;
    if ecarter_doublons {
        tx.execute(&format!("DELETE FROM {table} WHERE {colonne} = ?1"), [de])?;
    }
    Ok(())
}

/// Reporte les participations aux récits. Si les deux fiches ont le même rôle
/// dans un récit, il n'en reste qu'une, qui reçoit les preuves de l'autre.
fn reporter_participations(tx: &Transaction, de: i64, vers: i64) -> Result<()> {
    if !table_presente(tx, "story_people") {
        return Ok(());
    }
    tx.execute(
        "UPDATE chronicle_evidence SET story_person_id = (
             SELECT g.id FROM story_people a JOIN story_people g
                 ON g.story_id = a.story_id AND g.role = a.role AND g.person_id = ?2
             WHERE a.id = chronicle_evidence.story_person_id)
         WHERE story_person_id IN (
             SELECT a.id FROM story_people a JOIN story_people g
                 ON g.story_id = a.story_id AND g.role = a.role AND g.person_id = ?2
             WHERE a.person_id = ?1)",
        [de, vers],
    )?;
    reporter(tx, "story_people", "person_id", de, vers, true)
}

/// Refuse d'effacer une personne citée : le récit perdrait un participant.
fn refuser_si_citee(tx: &Transaction, id: i64) -> Result<()> {
    for (table, ou) in [("story_people", "récit(s)"), ("person_places", "lieu(x)")] {
        if !table_presente(tx, table) {
            continue;
        }
        let liens: i64 = tx.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE person_id = ?1"),
            [id],
            |r| r.get(0),
        )?;
        if liens > 0 {
            bail!(
                "la personne #{id} figure dans {liens} {ou} : retirer d'abord ces liens (supprimer_chronique), ou fusionner_personnes"
            );
        }
    }
    Ok(())
}

fn supprimer_lignes(tx: &Transaction, table: &str, colonne: &str, id: i64) -> Result<()> {
    if table_presente(tx, table) {
        tx.execute(&format!("DELETE FROM {table} WHERE {colonne} = ?1"), [id])?;
    }
    Ok(())
}

/// Efface les affirmations sur un sujet supprimé. Leurs liens vers les lectures
/// partent d'abord (les lectures restent), et une affirmation qui en remplaçait
/// une est conservée sans ce renvoi.
fn supprimer_affirmations(tx: &Transaction, sujet: &str, id: i64) -> Result<()> {
    if !table_presente(tx, "claims") {
        return Ok(());
    }
    const VISEES: &str = "SELECT id FROM claims WHERE subject_type = ?1 AND subject_id = ?2";
    if table_presente(tx, "claim_readings") {
        tx.execute(
            &format!("DELETE FROM claim_readings WHERE claim_id IN ({VISEES})"),
            params![sujet, id],
        )?;
    }
    tx.execute(
        &format!("UPDATE claims SET supersedes = NULL WHERE supersedes IN ({VISEES})"),
        params![sujet, id],
    )?;
    tx.execute(
        "DELETE FROM claims WHERE subject_type = ?1 AND subject_id = ?2",
        params![sujet, id],
    )?;
    Ok(())
}

fn identifiant(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Supprime les lignes qui référencent un événement via n'importe quelle clé
/// étrangère déclarée dans la base. Les noms sont lus dans SQLite, pas dans
/// une liste de tables susceptible d'être obsolète.
fn supprimer_dependances_evenement(tx: &Transaction, id: i64) -> Result<()> {
    let tables: Vec<String> = tx
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in tables {
        let references: Vec<(String, String)> = tx
            .prepare(&format!("PRAGMA foreign_key_list({})", identifiant(&table)))?
            .query_map([], |row| Ok((row.get(2)?, row.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (cible, colonne) in references {
            if cible.eq_ignore_ascii_case("events") {
                tx.execute(
                    &format!(
                        "DELETE FROM {} WHERE {} = ?1",
                        identifiant(&table),
                        identifiant(&colonne)
                    ),
                    [id],
                )?;
            }
        }
    }
    Ok(())
}

fn nom(tx: &Transaction, id: i64) -> Result<String> {
    Ok(
        tx.query_row("SELECT full_name FROM persons WHERE id = ?1", [id], |r| {
            r.get(0)
        })?,
    )
}

/// Oublie le lien Filae d'une personne supprimée : son numéro peut resservir,
/// et la suivante serait envoyée sur la fiche de l'ancienne.
fn oublier_lien_filae(tx: &Transaction, id: i64) -> Result<()> {
    if table_presente(tx, "parametres") {
        for prefixe in [filae::LINK_PREFIX, sync::VUE_PREFIX, sync::DOCS_PREFIX] {
            tx.execute(
                "DELETE FROM parametres WHERE cle = ?1",
                [format!("{prefixe}{id}")],
            )?;
        }
    }
    Ok(())
}

/// Retire un événement et ce qui en dépend.
fn effacer_evenement(tx: &Transaction, id: i64) -> Result<()> {
    supprimer_dependances_evenement(tx, id)?;
    supprimer_affirmations(tx, "event", id)?;
    tx.execute("DELETE FROM events WHERE id = ?1", [id])?;
    Ok(())
}

pub fn supprimer_evenement(
    tx: &Transaction,
    id: i64,
    motif: &str,
) -> Result<(Value, Option<String>)> {
    let (personne, genre, date): (i64, String, Option<String>) = tx
        .query_row(
            "SELECT person_id, kind, date FROM events WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("événement introuvable : #{id}"))?;
    effacer_evenement(tx, id)?;
    let resume = format!(
        "Événement #{id} « {genre} » ({}) de la personne #{personne} supprimé — {motif}",
        date.as_deref().unwrap_or("sans date")
    );
    Ok((
        json!({ "evenement_supprime": id, "personne_id": personne }),
        Some(resume),
    ))
}

/// Supprime une personne sans aucune relation (détacher d'abord ses liens).
pub fn supprimer_personne(
    tx: &Transaction,
    id: i64,
    motif: &str,
) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "persons", id)?;
    let liens: i64 = tx.query_row(
        "SELECT COUNT(*) FROM relations WHERE person_a = ?1 OR person_b = ?1",
        [id],
        |r| r.get(0),
    )?;
    if liens > 0 {
        bail!(
            "la personne #{id} a {liens} relation(s) : les détacher d'abord (detacher_branche), ou fusionner_personnes"
        );
    }
    refuser_si_citee(tx, id)?;
    let nom = nom(tx, id)?;
    let evenements: Vec<i64> = tx
        .prepare("SELECT id FROM events WHERE person_id = ?1")?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for evenement in &evenements {
        effacer_evenement(tx, *evenement)?;
    }
    for (table, colonne) in LIAISONS_PERSONNE {
        supprimer_lignes(tx, table, colonne, id)?;
    }
    supprimer_affirmations(tx, "person", id)?;
    oublier_lien_filae(tx, id)?;
    tx.execute("DELETE FROM persons WHERE id = ?1", [id])?;
    let resume = format!(
        "Personne #{id} « {nom} » supprimée avec {} événement(s) — {motif}",
        evenements.len()
    );
    Ok((
        json!({ "personne_supprimee": id, "nom": nom, "evenements_supprimes": evenements.len() }),
        Some(resume),
    ))
}

/// Fusionne `absorbe` dans `garde` : événements, relations, affirmations,
/// liaisons et médias sont reportés ; les relations devenues doublons sont
/// fusionnées (leurs preuves sont conservées) ; `absorbe` disparaît.
pub fn fusionner(
    tx: &Transaction,
    garde: i64,
    absorbe: i64,
    motif: &str,
) -> Result<(Value, Option<String>)> {
    if garde == absorbe {
        bail!("garde_id et absorbe_id doivent différer");
    }
    verifier_existence(tx, "persons", garde)?;
    verifier_existence(tx, "persons", absorbe)?;
    let entre_eux: i64 = tx.query_row(
        "SELECT COUNT(*) FROM relations WHERE (person_a = ?1 AND person_b = ?2) OR (person_a = ?2 AND person_b = ?1)",
        params![garde, absorbe],
        |r| r.get(0),
    )?;
    if entre_eux > 0 {
        bail!(
            "#{garde} et #{absorbe} sont reliés entre eux : ce ne sont pas des doublons (détacher le lien d'abord)"
        );
    }
    let graphe = Graphe::charger(tx)?;
    if graphe.ancetres(&[garde], 0, None).contains(&absorbe)
        || graphe.ancetres(&[absorbe], 0, None).contains(&garde)
    {
        bail!("fusion refusée : l'une des deux personnes descend de l'autre (cycle)");
    }
    let (nom_garde, nom_absorbe) = (nom(tx, garde)?, nom(tx, absorbe)?);

    for (table, colonne) in REFS_PERSONNE {
        reporter(tx, table, colonne, absorbe, garde, false)?;
    }
    for (table, colonne) in LIAISONS_PERSONNE {
        reporter(tx, table, colonne, absorbe, garde, true)?;
    }
    reporter_participations(tx, absorbe, garde)?;
    tx.execute(
        "UPDATE claims SET subject_id = ?2 WHERE subject_type = 'person' AND subject_id = ?1",
        params![absorbe, garde],
    )?;
    tx.execute(
        "UPDATE relations SET person_a = ?2 WHERE person_a = ?1",
        params![absorbe, garde],
    )?;
    tx.execute(
        "UPDATE relations SET person_b = ?2 WHERE person_b = ?1",
        params![absorbe, garde],
    )?;
    let doublons = fusionner_relations_doublons(tx, garde)?;

    let ajout = format!("Fusionné avec #{absorbe} {nom_absorbe} — {motif}");
    tx.execute(
        "UPDATE persons SET notes = CASE WHEN notes IS NULL OR notes = '' THEN ?2 ELSE notes || char(10) || ?2 END WHERE id = ?1",
        params![garde, ajout],
    )?;
    oublier_lien_filae(tx, absorbe)?;
    tx.execute("DELETE FROM persons WHERE id = ?1", [absorbe])?;
    let resume = format!(
        "Fusion : #{absorbe} {nom_absorbe} absorbée dans #{garde} {nom_garde} ({doublons} relation(s) doublon fusionnée(s)) — {motif}"
    );
    Ok((
        json!({ "personne_gardee": garde, "personne_absorbee": absorbe, "relations_doublons_fusionnees": doublons }),
        Some(resume),
    ))
}

/// Après report des relations, regroupe celles devenues identiques autour de
/// `garde` (même type, mêmes personnes ; l'union est symétrique) et reporte
/// leurs preuves sur la plus ancienne.
fn fusionner_relations_doublons(tx: &Transaction, garde: i64) -> Result<usize> {
    let lignes: Vec<(i64, i64, i64, String)> = tx
        .prepare("SELECT id, person_a, person_b, kind FROM relations WHERE person_a = ?1 OR person_b = ?1 ORDER BY id")?
        .query_map([garde], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut vues: Vec<(i64, i64, i64, String)> = Vec::new();
    let mut fusionnees = 0;
    for (id, a, b, genre) in lignes {
        let existante = vues.iter().find(|(_, va, vb, vk)| {
            *vk == genre && ((*va == a && *vb == b) || (genre == "époux" && *va == b && *vb == a))
        });
        match existante {
            Some((garde_id, ..)) => {
                for (table, colonne) in REFS_RELATION {
                    reporter(tx, table, colonne, id, *garde_id, true)?;
                }
                tx.execute(
                    "UPDATE claims SET subject_id = ?2 WHERE subject_type = 'relation' AND subject_id = ?1",
                    params![id, garde_id],
                )?;
                tx.execute("DELETE FROM relations WHERE id = ?1", [id])?;
                fusionnees += 1;
            }
            None => vues.push((id, a, b, genre)),
        }
    }
    Ok(fusionnees)
}
