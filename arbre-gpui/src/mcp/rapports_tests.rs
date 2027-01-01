//! Tests des outils de lecture « rapports » — inclus depuis `rapports.rs`.

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::mcp::graphe::tests::{BaseGraphe, args};

fn jouer(base: &BaseGraphe, outil: fn(&Path, &Option<JsonObject>) -> Result<Value>, valeur: Value) -> Result<Value> {
    outil(&base.0, &args(valeur))
}

#[test]
fn list_affirmations_filtre_et_compte() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO claims (id, subject_type, subject_id, proposition, status, certainty) VALUES
                (1, 'person', 1, 'Filiation TEST', 'proposed', 'A'),
                (2, 'relation', 3, 'Lien douteux', 'proposed', 'C'),
                (3, 'person', 2, 'Déjà validée', 'supported', 'B');",
        )
        .unwrap();
    let tous = jouer(&base, list_affirmations, json!({})).unwrap();
    assert_eq!(tous["total"], 3);
    let proposes = jouer(&base, list_affirmations, json!({"statut": "proposed"})).unwrap();
    assert_eq!(proposes["total"], 2);
    let cert_a = jouer(&base, list_affirmations, json!({"certitude": "A"})).unwrap();
    assert_eq!(cert_a["total"], 1);
    assert_eq!(cert_a["affirmations"][0]["id"], 1);
    let relation = jouer(&base, list_affirmations, json!({"sujet_type": "relation"})).unwrap();
    assert_eq!(relation["total"], 1);
    assert_eq!(relation["affirmations"][0]["sujet_id"], 3);
    assert!(jouer(&base, list_affirmations, json!({"statut": "invalide"})).is_err());
    assert!(jouer(&base, list_affirmations, json!({"certitude": "D"})).is_err());
}

#[test]
fn bilan_preuves_compte_les_liens_sans_a() {
    let base = BaseGraphe::nouvelle();
    // Relations parent : 1 (A), 2 (A), 3 (C), 4 (A) ; la relation 5 est « époux ».
    let bilan = jouer(&base, bilan_preuves, json!({})).unwrap();
    assert_eq!(bilan["liens_parent"]["total"], 4);
    assert_eq!(bilan["liens_parent"]["sans_preuve_A"], 1);
    assert_eq!(bilan["liens_parent"]["liste"][0]["relation_id"], 3);
    assert_eq!(bilan["liens_parent"]["liste"][0]["certitude_lien"], "C");
    assert_eq!(bilan["affirmations"]["proposed"], 0);
    assert_eq!(bilan["lectures"]["total"], 0);
}

#[test]
fn verifier_identite_recoupe_les_deux_fiches() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (6, 'Homonyme TEST'), (7, 'Autre TEST');
             INSERT INTO events (person_id, kind, date, place, details) VALUES
                (1, 'naissance', '1700', 'Metz', NULL),
                (6, 'naissance', '1700', 'Metz', NULL),
                (1, 'profession', NULL, NULL, 'Carreleur'),
                (6, 'profession', NULL, NULL, 'Carreleur'),
                (7, 'naissance', '1750', 'Nancy', NULL),
                (1, 'décès', '1760', 'Metz', NULL),
                (6, 'décès', '1760', 'Nancy', NULL);",
        )
        .unwrap();
    let r = jouer(&base, verifier_identite, json!({"personne_a": 1, "personne_b": 6})).unwrap();
    // Naissance date + lieu, décès date et profession commune concordent ;
    // décès lieu diverge (Metz vs Nancy).
    assert_eq!(r["concordances"], 4);
    assert_eq!(r["divergences"], 1);
    assert_eq!(r["personne_a"]["nom"], "Enfant TEST");
    assert!(jouer(&base, verifier_identite, json!({"personne_a": 1, "personne_b": 1})).is_err());
    assert!(jouer(&base, verifier_identite, json!({"personne_a": 1, "personne_b": 999})).is_err());
    // 1 et 7 : naissance date et lieu sont connues des deux côtés, divergentes.
    let r = jouer(&base, verifier_identite, json!({"personne_a": 1, "personne_b": 7})).unwrap();
    assert_eq!(r["indices"].as_array().unwrap().len(), 2);
    assert!(r["indices"].as_array().unwrap().iter().all(|i| i["concordant"] == false));
}
