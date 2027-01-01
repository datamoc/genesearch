//! Outils MCP de lecture « rapports » : liste des affirmations, tableau de
//! bord de preuve et recoupement d'identité (anti-homonymes).
//!
//! Lecture seule : la base est ouverte en READ_ONLY via `tools::connect`.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::mcp::graphe::{Graphe, lettre};
use crate::mcp::tools::{self, connect, id_arg, limit_arg};

fn texte_optionnel(args: &Option<JsonObject>, cle: &str) -> Result<Option<String>> {
    match args
        .as_ref()
        .and_then(|a| a.get(cle))
        .and_then(Value::as_str)
    {
        None => Ok(None),
        Some(texte) => Ok(Some(tools::clean_text(texte)?)),
    }
}

fn id_optionnel(args: &Option<JsonObject>, cle: &str) -> Result<Option<i64>> {
    match args.as_ref().and_then(|a| a.get(cle)) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            Ok(Some(v.as_i64().with_context(|| {
                format!("paramètre entier requis : {cle}")
            })?))
        }
    }
}

fn tronquer(texte: &str, max: usize) -> String {
    if texte.chars().count() <= max {
        texte.to_string()
    } else {
        format!("{}…", texte.chars().take(max).collect::<String>())
    }
}

/// Liste des affirmations (claims), avec filtres facultatifs : statut,
/// certitude, sujet (type et/ou id). `total` compte avant la limite.
pub fn list_affirmations(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let statut = texte_optionnel(args, "statut")?;
    if let Some(ref s) = statut
        && !matches!(
            s.as_str(),
            "proposed" | "supported" | "disputed" | "rejected"
        )
    {
        bail!("statut doit valoir proposed, supported, disputed ou rejected");
    }
    let certitude = texte_optionnel(args, "certitude")?;
    if let Some(ref c) = certitude
        && !matches!(c.as_str(), "A" | "B" | "C")
    {
        bail!("certitude doit valoir A, B ou C");
    }
    let sujet_type = texte_optionnel(args, "sujet_type")?;
    if let Some(ref s) = sujet_type
        && !matches!(s.as_str(), "person" | "event" | "relation")
    {
        bail!("sujet_type doit valoir person, event ou relation");
    }
    let sujet_id = id_optionnel(args, "sujet_id")?;
    let source_id = id_optionnel(args, "source_id")?;
    let agent = texte_optionnel(args, "agent")?;
    let limite = limit_arg(args, "limite", 20)?;
    let page = args
        .as_ref()
        .and_then(|a| a.get("page"))
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    let texte_complet = args
        .as_ref()
        .and_then(|a| a.get("texte_complet"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let offset = (page - 1).saturating_mul(limite);
    let conn = connect(db)?;
    let filtres = "WHERE (?1 IS NULL OR c.status = ?1)
        AND (?2 IS NULL OR c.certainty = ?2)
        AND (?3 IS NULL OR c.subject_type = ?3)
        AND (?4 IS NULL OR c.subject_id = ?4)
        AND (?5 IS NULL OR EXISTS (SELECT 1 FROM claim_readings cr
                                    JOIN readings r ON r.id = cr.reading_id
                                    WHERE cr.claim_id = c.id AND r.source_id = ?5))
        AND (?6 IS NULL OR c.created_by = ?6)";
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM claims c {filtres}"),
        params![
            statut.clone(),
            certitude.clone(),
            sujet_type.clone(),
            sujet_id,
            source_id,
            agent.clone()
        ],
        |r| r.get(0),
    )?;
    let mut statement = conn.prepare(&format!(
        "SELECT c.id, c.subject_type, c.subject_id, c.proposition, c.status, c.certainty,
                (SELECT COUNT(*) FROM claim_readings cr WHERE cr.claim_id = c.id), c.notes
         FROM claims c {filtres}
         ORDER BY c.id DESC LIMIT ?7 OFFSET ?8"
    ))?;
    let affirmations = statement
        .query_map(
            params![statut, certitude, sujet_type, sujet_id, source_id, agent, limite, offset],
            |row| {
                let proposition: String = row.get(3)?;
                let notes: Option<String> = row.get(7)?;
                let mut affirmation = json!({
                    "id": row.get::<_, i64>(0)?,
                    "sujet_type": row.get::<_, String>(1)?,
                    "sujet_id": row.get::<_, i64>(2)?,
                    "proposition": if texte_complet { proposition.clone() } else { tronquer(&proposition, 200) },
                    "statut": row.get::<_, String>(4)?,
                    "certitude": row.get::<_, Option<String>>(5)?,
                    "nb_lectures": row.get::<_, i64>(6)?,
                });
                if texte_complet {
                    affirmation["notes"] = json!(notes);
                }
                Ok(affirmation)
            },
        )?
        .collect::<rusqlite::Result<Vec<Value>>>()?;
    let pages = if total == 0 {
        0
    } else {
        (total + limite - 1) / limite
    };
    Ok(json!({
        "total": total,
        "page": page,
        "limite": limite,
        "pages": pages,
        "texte_complet": texte_complet,
        "affirmations": affirmations,
    }))
}

fn comptes(conn: &Connection, sql: &str) -> Result<HashMap<String, i64>> {
    let mut statement = conn.prepare(sql)?;
    let lignes = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lignes.into_iter().collect())
}

/// Tableau de bord de preuve : liens de filiation sans preuve A (même règle
/// de niveau que le graphe, qui combine la table `evidence` et les
/// affirmations), compteurs de la table `evidence` et des affirmations
/// (par statut et par certitude), lectures sans transcription.
pub fn bilan_preuves(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let limite = limit_arg(args, "limite", 20)?;
    let conn = connect(db)?;
    let graphe = Graphe::charger(&conn)?;
    let mut statement = conn.prepare(
        "SELECT id, person_a, person_b FROM relations WHERE kind = 'parent' ORDER BY id",
    )?;
    let liens = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total = liens.len() as i64;
    let mut sans_a = 0i64;
    let mut liste = Vec::new();
    for (relation, parent, enfant) in liens {
        let niveau = graphe.niveau(relation);
        if niveau < 3 {
            sans_a += 1;
            if liste.len() < limite as usize {
                liste.push(json!({
                    "relation_id": relation, "parent": parent, "enfant": enfant,
                    "certitude_lien": lettre(niveau),
                }));
            }
        }
    }
    let par_statut = comptes(&conn, "SELECT status, COUNT(*) FROM claims GROUP BY status")?;
    let evidence_total: i64 = conn.query_row("SELECT COUNT(*) FROM evidence", [], |r| r.get(0))?;
    let evidence_par_certitude = comptes(
        &conn,
        "SELECT COALESCE(certainty, 'sans_certitude'), COUNT(*) FROM evidence GROUP BY 1",
    )?;
    let claims_par_certitude = comptes(
        &conn,
        "SELECT COALESCE(certainty, 'sans_certitude'), COUNT(*) FROM claims GROUP BY 1",
    )?;
    let lectures_total: i64 = conn.query_row("SELECT COUNT(*) FROM readings", [], |r| r.get(0))?;
    let sans_transcription: i64 = conn.query_row(
        "SELECT COUNT(*) FROM readings WHERE trim(coalesce(transcription, '')) = ''",
        [],
        |r| r.get(0),
    )?;
    Ok(json!({
        "liens_parent": { "total": total, "sans_preuve_A": sans_a, "liste": liste },
        "evidence": {
            "total": evidence_total,
            "A": evidence_par_certitude.get("A").copied().unwrap_or(0),
            "B": evidence_par_certitude.get("B").copied().unwrap_or(0),
            "C": evidence_par_certitude.get("C").copied().unwrap_or(0),
            "sans_certitude": evidence_par_certitude.get("sans_certitude").copied().unwrap_or(0),
        },
        "affirmations": {
            "proposed": par_statut.get("proposed").copied().unwrap_or(0),
            "supported": par_statut.get("supported").copied().unwrap_or(0),
            "disputed": par_statut.get("disputed").copied().unwrap_or(0),
            "rejected": par_statut.get("rejected").copied().unwrap_or(0),
            "par_certitude": {
                "A": claims_par_certitude.get("A").copied().unwrap_or(0),
                "B": claims_par_certitude.get("B").copied().unwrap_or(0),
                "C": claims_par_certitude.get("C").copied().unwrap_or(0),
                "sans_certitude": claims_par_certitude.get("sans_certitude").copied().unwrap_or(0),
            },
        },
        "lectures": { "total": lectures_total, "sans_transcription": sans_transcription },
    }))
}

/// Recoupement factuel de deux personnes (anti-homonymes) : dates et lieux de
/// naissance/décès, professions, conjoints et parents. Donne les concordances
/// et les écarts, sans conclure à la place du lecteur ; les indices ne portent
/// que sur des valeurs connues des deux côtés.
pub fn verifier_identite(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let a = id_arg(args, "personne_a")?;
    let b = id_arg(args, "personne_b")?;
    if a == b {
        bail!("personne_a et personne_b doivent être deux personnes différentes");
    }
    let conn = connect(db)?;
    let fiche_a = fiche(&conn, a)?;
    let fiche_b = fiche(&conn, b)?;
    let indices = comparer(&fiche_a, &fiche_b);
    Ok(json!({
        "personne_a": fiche_a,
        "personne_b": fiche_b,
        "indices": indices,
        "a_conclure": false,
        "note": "Concordances et écarts listés dans « indices » ; la conclusion sur l'identité t'appartient (règle 5), avant fusionner_personnes.",
    }))
}

/// Fiche factuelle d'une personne : nom, naissances, décès, professions,
/// conjoints et parents (ids et noms).
fn fiche(conn: &Connection, id: i64) -> Result<Value> {
    let nom: String = conn
        .query_row("SELECT full_name FROM persons WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .with_context(|| format!("personne introuvable : #{id}"))?;
    let evenements = |kinds: &str| -> Result<Vec<(Option<String>, Option<String>)>> {
        let mut statement = conn.prepare(&format!(
            "SELECT date, place FROM events WHERE person_id = ?1 AND kind IN ({kinds})"
        ))?;
        Ok(statement
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    };
    let naissances = evenements("'naissance', 'baptême'")?;
    let deces = evenements("'décès'")?;
    let mut statement = conn.prepare(
        "SELECT details FROM events WHERE person_id = ?1 AND kind = 'profession' AND details IS NOT NULL",
    )?;
    let professions = statement
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let liees = |sql: &str| -> Result<Vec<Value>> {
        let mut statement = conn.prepare(sql)?;
        Ok(statement
            .query_map([id], |r| {
                Ok(json!({ "id": r.get::<_, i64>(0)?, "nom": r.get::<_, String>(1)? }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    };
    let conjoints = liees(
        "SELECT p.id, p.full_name FROM relations r
         JOIN persons p ON p.id = CASE WHEN r.person_a = ?1 THEN r.person_b ELSE r.person_a END
         WHERE r.kind = 'époux' AND (r.person_a = ?1 OR r.person_b = ?1)",
    )?;
    let parents = liees(
        "SELECT p.id, p.full_name FROM relations r JOIN persons p ON p.id = r.person_a
         WHERE r.kind = 'parent' AND r.person_b = ?1",
    )?;
    Ok(json!({
        "id": id, "nom": nom,
        "naissances": naissances.iter().map(|(d, p)| json!({"date": d, "lieu": p})).collect::<Vec<_>>(),
        "deces": deces.iter().map(|(d, p)| json!({"date": d, "lieu": p})).collect::<Vec<_>>(),
        "professions": professions,
        "conjoints": conjoints,
        "parents": parents,
    }))
}

fn premier(evenements: &Value, champ: &str) -> Option<String> {
    evenements
        .as_array()?
        .first()?
        .get(champ)?
        .as_str()
        .map(str::to_string)
}

fn liste_ids(liste: &Value) -> Vec<i64> {
    liste
        .as_array()
        .map(|l| l.iter().filter_map(|v| v["id"].as_i64()).collect())
        .unwrap_or_default()
}

fn liste_textes(liste: &Value) -> Vec<String> {
    liste
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Indices de recoupement : un indice n'existe que si les deux personnes ont
/// une valeur connue pour l'élément comparé.
fn comparer(fiche_a: &Value, fiche_b: &Value) -> Vec<Value> {
    let mut indices = Vec::new();
    for (cle, label) in [("naissances", "naissance"), ("deces", "décès")] {
        for champ in ["date", "lieu"] {
            let (va, vb) = (premier(&fiche_a[cle], champ), premier(&fiche_b[cle], champ));
            if let (Some(a), Some(b)) = (va, vb) {
                indices.push(json!({
                    "element": format!("{label} {champ}"), "a": a, "b": b,
                    "concordant": a == b,
                }));
            }
        }
    }
    let profs_a = liste_textes(&fiche_a["professions"]);
    let profs_b = liste_textes(&fiche_b["professions"]);
    if !profs_a.is_empty() && !profs_b.is_empty() {
        let communes: Vec<_> = profs_a.iter().filter(|p| profs_b.contains(p)).collect();
        indices.push(json!({
            "element": "profession commune", "a": profs_a, "b": profs_b,
            "communes": communes, "concordant": !communes.is_empty(),
        }));
    }
    let conjoints_a = liste_ids(&fiche_a["conjoints"]);
    let conjoints_b = liste_ids(&fiche_b["conjoints"]);
    if !conjoints_a.is_empty() && !conjoints_b.is_empty() {
        let communs: Vec<_> = conjoints_a
            .iter()
            .filter(|c| conjoints_b.contains(c))
            .collect();
        indices.push(json!({
            "element": "conjoint commun", "a": conjoints_a, "b": conjoints_b,
            "communs": communs, "concordant": !communs.is_empty(),
        }));
    }
    indices
}

#[cfg(test)]
#[path = "rapports_tests.rs"]
mod tests;
