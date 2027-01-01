//! Tests du parcours du graphe — inclus depuis `graphe.rs`. Fournit aussi la
//! base jetable réutilisée par les tests d'édition.

use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;

/// Généalogie jetable : 1 (enfant) ← 2 (père) ← 4 (« Seigneur de Vaux ») ← 5,
/// et 1 ← 3 (mère). Preuves A sur les liens 2→1, 3→1 et 5→4 ; le lien 4→2
/// (relation 3) n'a aucune preuve.
pub(crate) struct BaseGraphe(pub PathBuf);

impl BaseGraphe {
    pub(crate) fn nouvelle() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let chemin = std::env::temp_dir().join(format!(
            "arbre-graphe-test-{}-{unique}.db",
            std::process::id()
        ));
        let conn = Connection::open(&chemin).unwrap();
        // Le vrai schéma : ses clés étrangères et contraintes font partie du test.
        crate::services::apply_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (1,'Enfant TEST'),(2,'Père TEST'),
                (3,'Mère TEST'),(4,'Aïeul VAUX'),(5,'Ancêtre VAUX');
             INSERT INTO events (person_id, kind, details) VALUES (4,'profession','Seigneur de Vaux');
             INSERT INTO relations (id, person_a, person_b, kind) VALUES
                (1,2,1,'parent'),(2,3,1,'parent'),(3,4,2,'parent'),(4,5,4,'parent'),(5,2,3,'époux');
             INSERT INTO evidence (claim, relation_id, certainty) VALUES
                ('a',1,'A'),('b',2,'A'),('c',4,'A'),('d',3,'C');",
        )
        .unwrap();
        Self(chemin)
    }
}

impl Drop for BaseGraphe {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(format!("{}.verrou", self.0.display()));
        // Sauvegardes créées par les écritures MCP dans <temp>/tmp.
        let stem = self
            .0
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if let Ok(entrees) = std::fs::read_dir(std::env::temp_dir().join("tmp")) {
            for entree in entrees.flatten() {
                if entree.file_name().to_string_lossy().starts_with(&stem) {
                    let _ = std::fs::remove_file(entree.path());
                }
            }
        }
    }
}

pub(crate) fn args(valeur: Value) -> Option<JsonObject> {
    valeur.as_object().cloned()
}

#[test]
fn la_famille_donne_les_liens_et_leur_preuve() {
    let base = BaseGraphe::nouvelle();
    let famille = get_family(&base.0, &args(json!({"id": 1}))).unwrap();
    assert_eq!(famille["parents"].as_array().unwrap().len(), 2);
    assert_eq!(famille["parents"][0]["certitude_lien"], "A");
    let mere = get_family(&base.0, &args(json!({"id": 3}))).unwrap();
    assert_eq!(mere["conjoints"][0]["id"], 2);
    assert_eq!(mere["enfants"][0]["id"], 1);
}

#[test]
fn la_chaine_est_aussi_solide_que_son_maillon_le_plus_faible() {
    let base = BaseGraphe::nouvelle();
    let r = get_ancestors(&base.0, &args(json!({"id": 1}))).unwrap();
    let par_id = |id: i64| {
        r["personnes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(par_id(2)["chaine_prouvee"], true);
    assert_eq!(par_id(4)["certitude_chaine"], "C"); // lien 4→2 en C
    assert_eq!(par_id(5)["certitude_chaine"], "C");
    assert_eq!(par_id(5)["generation"], 3);
    assert_eq!(r["chaine_prouvee_A"], 2);
    let court = get_ancestors(&base.0, &args(json!({"id": 1, "generations": 1}))).unwrap();
    assert_eq!(court["total"], 2);
}

#[test]
fn les_descendants_remontent_la_chaine_depuis_le_depart() {
    let base = BaseGraphe::nouvelle();
    let r = get_descendants(&base.0, &args(json!({"id": 5, "generations": 10}))).unwrap();
    assert_eq!(r["total"], 3); // 4, 2, 1 (3 n'est pas descendante de 5)
    let ids: Vec<i64> = r["personnes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![4, 2, 1]);
}

#[test]
fn le_chemin_de_parente_traverse_les_unions() {
    let base = BaseGraphe::nouvelle();
    let r = find_relationship_path(&base.0, &args(json!({"de": 3, "vers": 5}))).unwrap();
    assert_eq!(r["trouve"], true);
    assert_eq!(r["certitude_chaine"], Value::Null); // l'union 3–2 n'a aucune preuve
    let ids: Vec<i64> = r["chemin"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![3, 2, 4, 5]);
    let rien = find_relationship_path(&base.0, &args(json!({"de": 1, "vers": 99})));
    assert!(rien.is_err());
}

#[test]
fn l_audit_signale_le_lien_non_prouve_menant_au_seigneur() {
    let base = BaseGraphe::nouvelle();
    let r = audit_lignee(&base.0, &args(json!({"id": 1}))).unwrap();
    assert_eq!(r["ancetres_chaine_A"], 3); // 1, 2, 3
    let liens = r["liens_a_prouver_ou_detacher"].as_array().unwrap();
    assert_eq!(liens.len(), 1);
    assert_eq!(liens[0]["relation_id"], 3);
    assert_eq!(liens[0]["taille_branche"], 2);
    assert_eq!(liens[0]["exemples"][0]["id"], 4);
    let sans = audit_lignee(&base.0, &args(json!({"id": 1, "mots_cles": ["comte"]}))).unwrap();
    assert!(
        sans["liens_a_prouver_ou_detacher"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// Validation manuelle sur une vraie base : `ARBRE_TEST_BASE=chemin cargo test
/// --bin arbre-gpui audit_sur_base_reelle -- --ignored --nocapture`.
#[test]
#[ignore]
fn audit_sur_base_reelle() {
    let Ok(chemin) = std::env::var("ARBRE_TEST_BASE") else {
        return;
    };
    let chemin = std::path::PathBuf::from(chemin);
    let r = audit_lignee(
        &chemin,
        &args(json!({"id": 1, "racines_prouvees": [16, 17]})),
    )
    .unwrap();
    println!("{}", serde_json::to_string_pretty(&r).unwrap());
    let a = get_ancestors(
        &chemin,
        &args(json!({"id": 1, "generations": 3, "limite": 5})),
    )
    .unwrap();
    println!("{}", serde_json::to_string_pretty(&a).unwrap());
}

#[test]
fn une_affirmation_proposee_ne_compte_que_si_une_lecture_la_soutient() {
    let base = BaseGraphe::nouvelle();
    let conn = Connection::open(&base.0).unwrap();
    // La relation 3 n'a qu'une preuve C.
    conn.execute_batch(
        "INSERT INTO claims (id, subject_type, subject_id, proposition, status, certainty)
            VALUES (1, 'relation', 3, 'sans lecture', 'proposed', 'A');
         INSERT INTO sources (id, label) VALUES (1, 'Acte');
         INSERT INTO readings (id, source_id) VALUES (1, 1);",
    )
    .unwrap();
    let niveau = || Graphe::charger(&conn).unwrap().niveau(3);
    assert_eq!(niveau(), 1);
    conn.execute(
        "INSERT INTO claim_readings (claim_id, reading_id, stance) VALUES (1, 1, 'contradicts')",
        [],
    )
    .unwrap();
    assert_eq!(niveau(), 1);
    conn.execute("UPDATE claim_readings SET stance = 'supports'", [])
        .unwrap();
    assert_eq!(niveau(), NIVEAU_A);
    conn.execute("UPDATE claims SET status = 'rejected'", [])
        .unwrap();
    assert_eq!(niveau(), 1);
}

#[test]
fn liens_a_prouver_est_classes_par_dependance_et_date() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO events (id, person_id, kind, date, place)
             VALUES (100, 2, 'naissance', '1700', 'Metz');",
        )
        .unwrap();
    let tous = liens_a_prouver(&base.0, &args(json!({"id": 1, "tout": true}))).unwrap();
    assert_eq!(tous["total_liens"], 4);
    let liens = tous["liens"].as_array().unwrap();
    assert_eq!(
        liens[0]["relation_id"], 1,
        "le lien le plus dépendant vient en premier"
    );
    let relation3 = liens.iter().find(|l| l["relation_id"] == 3).unwrap();
    assert_eq!(relation3["date"], "1700");
    assert_eq!(relation3["lieu"], "Metz");

    let sans_a = liens_a_prouver(&base.0, &args(json!({"id": 1}))).unwrap();
    let ids: Vec<i64> = sans_a["liens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["relation_id"].as_i64().unwrap())
        .collect();
    assert!(ids.contains(&3));
    assert!(!ids.contains(&1));
}
