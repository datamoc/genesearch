//! Tests des lieux et récits — inclus depuis `chronique.rs`.

use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::mcp::edition;
use crate::mcp::graphe::tests::{BaseGraphe, args};

fn jouer(base: &BaseGraphe, outil: &str, valeur: Value) -> Result<Value> {
    edition::executer(&base.0, &edition::preparer(outil, &args(valeur))?)
}

fn lire(base: &BaseGraphe, valeur: Value) -> Value {
    get_chronique(&base.0, &args(valeur)).unwrap()
}

fn compte(base: &BaseGraphe, sql: &str) -> i64 {
    Connection::open(&base.0)
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

/// Un château (lieu 2, dans le lieu 1), un récit, deux participants.
fn base_racontee() -> BaseGraphe {
    let base = BaseGraphe::nouvelle();
    for (outil, valeur) in [
        ("creer_lieu", json!({"nom": "Raulhac", "type": "commune"})),
        (
            "creer_lieu",
            json!({"nom": "Messilhac", "type": "chateau", "dans_lieu_id": 1, "histoire": "Bâti au XIVe."}),
        ),
        (
            "creer_recit",
            json!({"titre": "Siège", "type": "bataille", "date": "1562"}),
        ),
        (
            "relier_chronique",
            json!({"recit_id": 1, "personne_id": 4, "role": "assiégé"}),
        ),
        (
            "relier_chronique",
            json!({"recit_id": 1, "personne_id": 5, "role": "assiégé"}),
        ),
        ("relier_chronique", json!({"recit_id": 1, "lieu_id": 2})),
        (
            "relier_chronique",
            json!({"lieu_id": 2, "personne_id": 5, "role": "seigneur", "date": "1560"}),
        ),
        ("relier_chronique", json!({"lieu_id": 2, "evenement_id": 1})),
        (
            "relier_chronique",
            json!({"recit_id": 1, "evenement_id": 1}),
        ),
        (
            "prouver_chronique",
            json!({"element": "participation", "id": 2, "affirmation": "présent", "certitude": "C"}),
        ),
    ] {
        jouer(&base, outil, valeur).unwrap_or_else(|e| panic!("{outil} : {e:#}"));
    }
    base
}

#[test]
fn un_lieu_raconte_se_relit_avec_ses_gens() {
    let base = base_racontee();
    let lieu = lire(&base, json!({"lieu_id": 2}));
    assert_eq!(lieu["nom"], "Messilhac, Raulhac");
    assert_eq!(lieu["occupants"][0]["personne_id"], 5);
    assert_eq!(lieu["recits"][0]["titre"], "Siège");
    assert_eq!(lieu["evenements"][0]["evenement_id"], 1);
    let recit = lire(&base, json!({"recit_id": 1}));
    assert_eq!(recit["participants"][1]["preuves"][0]["certitude"], "C");
    assert_eq!(recit["lieux"][0]["lieu_id"], 2);
    assert_eq!(
        lire(&base, json!({"personne_id": 5}))["recits"][0]["role"],
        "assiégé"
    );
    let trouve = tools::search_full_text(&base.0, &args(json!({"requete": "siege"}))).unwrap();
    assert_eq!(trouve["recits"][0]["recit_id"], 1);
    assert_eq!(lire(&base, json!({}))["lieux"].as_array().unwrap().len(), 2);
}

#[test]
fn les_demandes_incoherentes_sont_refusees_sans_rien_ecrire() {
    let base = base_racontee();
    let avant = compte(&base, "SELECT COUNT(*) FROM research_log");
    for (outil, valeur) in [
        ("creer_lieu", json!({"nom": "X", "type": "soucoupe"})),
        ("creer_lieu", json!({"nom": "X", "latitude": 45})),
        ("modifier_lieu", json!({"id": 1, "dans_lieu_id": 2})),
        ("modifier_lieu", json!({"id": 1})),
        ("creer_recit", json!({"type": "bataille"})),
        ("modifier_recit", json!({"id": 1, "dans_recit_id": 1})),
        ("relier_chronique", json!({"recit_id": 1})),
        (
            "relier_chronique",
            json!({"recit_id": 1, "lieu_id": 2, "personne_id": 1}),
        ),
        (
            "relier_chronique",
            json!({"recit_id": 1, "personne_id": 4, "role": "assiégé"}),
        ),
        (
            "relier_chronique",
            json!({"recit_id": 1, "personne_id": 1, "date": "1562"}),
        ),
        (
            "relier_chronique",
            json!({"lieu_id": 2, "personne_id": 1, "role": "fantôme"}),
        ),
        (
            "prouver_chronique",
            json!({"element": "recit", "id": 1, "affirmation": "x", "certitude": "A"}),
        ),
        (
            "prouver_chronique",
            json!({"element": "recit", "id": 1, "affirmation": "x", "certitude": "B"}),
        ),
        (
            "illustrer_chronique",
            json!({"element": "lieu", "id": 2, "fichier": "../ailleurs.jpg"}),
        ),
        (
            "illustrer_chronique",
            json!({"element": "lieu", "id": 2, "fichier": "\\\\serveur\\partage\\vue.jpg"}),
        ),
        (
            "supprimer_chronique",
            json!({"element": "lieu", "id": 2, "motif": "x"}),
        ),
    ] {
        assert!(
            jouer(&base, outil, valeur.clone()).is_err(),
            "{outil} {valeur}"
        );
    }
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM research_log"), avant);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM places"), 2);
}

#[test]
fn supprimer_un_recit_puis_annuler_le_rend_avec_ses_liens() {
    let base = base_racontee();
    let r = jouer(
        &base,
        "supprimer_chronique",
        json!({"element": "recit", "id": 1, "motif": "essai"}),
    )
    .unwrap();
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM story_people"), 0);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM chronicle_evidence"), 0);
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM story_people"), 2);
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM chronicle_evidence"), 1);
}

#[test]
fn une_personne_citee_ne_s_efface_pas_et_un_evenement_perd_ses_liens() {
    let base = base_racontee();
    jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Témoin", "nom": "Test"}),
    )
    .unwrap();
    jouer(
        &base,
        "relier_chronique",
        json!({"recit_id": 1, "personne_id": 6}),
    )
    .unwrap();
    let refus = jouer(&base, "supprimer_personne", json!({"id": 6, "motif": "x"})).unwrap_err();
    assert!(format!("{refus:#}").contains("récit"), "{refus:#}");
    jouer(&base, "supprimer_evenement", json!({"id": 1, "motif": "x"})).unwrap();
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM story_events"), 0);
}

#[test]
fn fusionner_reporte_recits_lieux_et_preuves() {
    let base = base_racontee();
    // 6 est un doublon de 4, avec le même rôle dans le récit et une preuve.
    jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Aïeul", "nom": "Vaux"}),
    )
    .unwrap();
    jouer(
        &base,
        "relier_chronique",
        json!({"recit_id": 1, "personne_id": 6, "role": "assiégé"}),
    )
    .unwrap();
    jouer(
        &base,
        "relier_chronique",
        json!({"lieu_id": 2, "personne_id": 6}),
    )
    .unwrap();
    jouer(
        &base,
        "prouver_chronique",
        json!({"element": "participation", "id": 3, "affirmation": "vu", "certitude": "C"}),
    )
    .unwrap();
    let r = jouer(
        &base,
        "fusionner_personnes",
        json!({"garde_id": 4, "absorbe_id": 6, "motif": "doublon"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM story_people WHERE person_id = 4"
        ),
        1
    );
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM story_people"), 2);
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM person_places WHERE person_id = 4"
        ),
        1
    );
    assert_eq!(
        compte(
            &base,
            "SELECT story_person_id FROM chronicle_evidence WHERE claim = 'vu'"
        ),
        1
    );
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT story_person_id FROM chronicle_evidence WHERE claim = 'vu'"
        ),
        3
    );
}

#[test]
fn une_base_plus_ancienne_est_refusee_clairement() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch("DROP TABLE chronicle_evidence")
        .unwrap();
    let refus = jouer(&base, "creer_lieu", json!({"nom": "X"})).unwrap_err();
    assert!(
        format!("{refus:#}").contains("migrate_v0140_to_v0150"),
        "{refus:#}"
    );
}

#[test]
fn chaque_outil_declare_est_servi_et_autorisable() {
    let declares: Vec<String> = definitions().iter().map(|o| o.name.to_string()).collect();
    for outil in OUTILS {
        assert!(declares.iter().any(|d| d == outil), "{outil}");
        assert!(
            crate::mcp::droits::PORTEES_MCP.contains(&format!("mcp:{outil}").as_str()),
            "{outil}"
        );
    }
}
