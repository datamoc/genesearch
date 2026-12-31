//! Tests de l'édition du graphe — inclus depuis `edition.rs`.

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::mcp::graphe::tests::{BaseGraphe, args};

fn jouer(base: &BaseGraphe, outil: &str, valeur: serde_json::Value) -> Result<Value> {
    let edition = preparer(outil, &args(valeur))?;
    executer(&base.0, &edition)
}

fn compte(base: &BaseGraphe, sql: &str) -> i64 {
    Connection::open(&base.0).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn detacher_puis_rattacher_rend_la_base_identique() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(&base, "detacher_branche", json!({"relation_id": 3, "motif": "aucun acte"})).unwrap();
    assert_eq!(r["personnes_detachees_de_la_lignee"], 2); // 4 et 5
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM relations WHERE id = 3"), 0);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM persons"), 5); // personne supprimée : aucune
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM evidence WHERE relation_id = 3"), 1);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM research_log"), 1);
    // Déjà détachée : refus clair.
    assert!(jouer(&base, "detacher_branche", json!({"relation_id": 3, "motif": "x"})).is_err());

    let affirmation = r["affirmation_id"].as_i64().unwrap();
    jouer(&base, "rattacher_branche", json!({"affirmation_id": affirmation})).unwrap();
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM relations WHERE id = 3 AND person_a = 4 AND person_b = 2 AND kind = 'parent'"), 1);
    // Un détachement annulé ne peut pas être rejoué.
    assert!(jouer(&base, "rattacher_branche", json!({"affirmation_id": affirmation})).is_err());
}

#[test]
fn detacher_par_paire_parent_enfant() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(&base, "detacher_branche", json!({"parent_id": 5, "enfant_id": 4, "motif": "test"})).unwrap();
    assert_eq!(r["relation_id"], 4);
    assert_eq!(r["personnes_detachees_de_la_lignee"], 1);
}

#[test]
fn ajouter_relation_refuse_cycles_doublons_et_auto_lien() {
    let base = BaseGraphe::nouvelle();
    // 1 est un descendant de 5 : faire de 1 le parent de 5 créerait un cycle.
    assert!(jouer(&base, "ajouter_relation", json!({"type": "parent", "personne_a": 1, "personne_b": 5})).is_err());
    assert!(jouer(&base, "ajouter_relation", json!({"type": "parent", "personne_a": 2, "personne_b": 1})).is_err());
    assert!(jouer(&base, "ajouter_relation", json!({"type": "époux", "personne_a": 3, "personne_b": 2})).is_err());
    assert!(jouer(&base, "ajouter_relation", json!({"type": "parent", "personne_a": 1, "personne_b": 1})).is_err());
    assert!(jouer(&base, "ajouter_relation", json!({"type": "parent", "personne_a": 1, "personne_b": 99})).is_err());
    let ok = jouer(&base, "ajouter_relation", json!({"type": "parent", "personne_a": 5, "personne_b": 3})).unwrap();
    assert!(ok["relation_id"].as_i64().unwrap() > 5);
}

#[test]
fn creer_et_modifier_une_personne_puis_ajouter_un_evenement() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(&base, "creer_personne", json!({"prenoms": "Marie", "nom": "Dupont", "sexe": "F"})).unwrap();
    assert_eq!(r["nom_complet"], "Marie DUPONT");
    let id = r["personne_id"].as_i64().unwrap();
    let m = jouer(&base, "modifier_personne", json!({"id": id, "nom": "Durand"})).unwrap();
    assert_eq!(m["nom_complet"], "Marie DURAND");
    assert_eq!(compte(&base, &format!("SELECT COUNT(*) FROM persons WHERE id = {id} AND sex = 'F'")), 1);
    jouer(&base, "ajouter_evenement", json!({"personne_id": id, "type": "naissance", "date": "1700", "lieu": "Metz"})).unwrap();
    assert_eq!(compte(&base, &format!("SELECT COUNT(*) FROM events WHERE person_id = {id}")), 1);
    assert!(jouer(&base, "modifier_personne", json!({"id": id})).is_err());
    assert!(jouer(&base, "modifier_personne", json!({"id": 999, "nom": "X"})).is_err());
    assert!(jouer(&base, "creer_personne", json!({"prenoms": "A", "nom": "B", "sexe": "Z"})).is_err());
    assert!(jouer(&base, "ajouter_evenement", json!({"personne_id": 999, "type": "décès"})).is_err());
}

#[test]
fn fusionner_reporte_tout_et_fusionne_les_relations_doublons() {
    let base = BaseGraphe::nouvelle();
    {
        let conn = Connection::open(&base.0).unwrap();
        // 6 est un doublon de 2 : même enfant (1) avec sa propre preuve, plus un événement.
        conn.execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (6, 'Père TEST bis');
             INSERT INTO relations (id, person_a, person_b, kind) VALUES (6, 6, 1, 'parent');
             INSERT INTO evidence (relation_id, certainty) VALUES (6, 'B');
             INSERT INTO events (person_id, kind, details) VALUES (6, 'profession', 'Laboureur');",
        )
        .unwrap();
    }
    // Deux personnes reliées entre elles ne sont pas des doublons.
    assert!(jouer(&base, "fusionner_personnes", json!({"garde_id": 2, "absorbe_id": 3, "motif": "x"})).is_err());
    // Ascendant et descendant : cycle refusé.
    assert!(jouer(&base, "fusionner_personnes", json!({"garde_id": 1, "absorbe_id": 5, "motif": "x"})).is_err());
    let r = jouer(&base, "fusionner_personnes", json!({"garde_id": 2, "absorbe_id": 6, "motif": "même homme"})).unwrap();
    assert_eq!(r["relations_doublons_fusionnees"], 1);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM persons WHERE id = 6"), 0);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM events WHERE person_id = 2 AND details = 'Laboureur'"), 1);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM relations WHERE person_a = 2 AND person_b = 1"), 1);
    // La preuve de la relation doublon a été reportée sur la relation conservée (1).
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM evidence WHERE relation_id = 1"), 2);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM persons WHERE id = 2 AND notes LIKE '%même homme%'"), 1);
}

#[test]
fn supprimer_evenement_et_personne_avec_garde_fous() {
    let base = BaseGraphe::nouvelle();
    // Personne reliée : refus.
    assert!(jouer(&base, "supprimer_personne", json!({"id": 4, "motif": "x"})).is_err());
    let nouvelle = jouer(&base, "creer_personne", json!({"prenoms": "Test", "nom": "Isolé"})).unwrap();
    let id = nouvelle["personne_id"].as_i64().unwrap();
    let ev = jouer(&base, "ajouter_evenement", json!({"personne_id": id, "type": "naissance"})).unwrap();
    let evenement = ev["evenement_id"].as_i64().unwrap();
    jouer(&base, "modifier_evenement", json!({"id": evenement, "date": "1650"})).unwrap();
    assert_eq!(compte(&base, &format!("SELECT COUNT(*) FROM events WHERE id = {evenement} AND date = '1650'")), 1);
    assert!(jouer(&base, "modifier_evenement", json!({"id": evenement})).is_err());
    jouer(&base, "supprimer_evenement", json!({"id": evenement, "motif": "saisie erronée"})).unwrap();
    assert_eq!(compte(&base, &format!("SELECT COUNT(*) FROM events WHERE id = {evenement}")), 0);
    assert!(jouer(&base, "supprimer_evenement", json!({"id": evenement, "motif": "x"})).is_err());
    jouer(&base, "supprimer_personne", json!({"id": id, "motif": "doublon de saisie"})).unwrap();
    assert_eq!(compte(&base, &format!("SELECT COUNT(*) FROM persons WHERE id = {id}")), 0);
}
