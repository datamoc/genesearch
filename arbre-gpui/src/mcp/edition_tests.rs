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
    Connection::open(&base.0)
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

#[test]
fn detacher_puis_rattacher_rend_la_base_identique() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(
        &base,
        "detacher_branche",
        json!({"relation_id": 3, "motif": "aucun acte"}),
    )
    .unwrap();
    assert_eq!(r["personnes_detachees_de_la_lignee"], 2); // 4 et 5
    assert_eq!(
        compte(&base, "SELECT COUNT(*) FROM relations WHERE id = 3"),
        0
    );
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM persons"), 5); // personne supprimée : aucune
    // La preuve reste en base, déliée : aucune relation ne peut en hériter.
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM evidence"), 4);
    assert_eq!(
        compte(&base, "SELECT COUNT(*) FROM evidence WHERE relation_id = 3"),
        0
    );
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM research_log"), 1);
    // Déjà détachée : refus clair.
    assert!(
        jouer(
            &base,
            "detacher_branche",
            json!({"relation_id": 3, "motif": "x"})
        )
        .is_err()
    );

    let affirmation = r["affirmation_id"].as_i64().unwrap();
    jouer(
        &base,
        "rattacher_branche",
        json!({"affirmation_id": affirmation}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM relations WHERE id = 3 AND person_a = 4 AND person_b = 2 AND kind = 'parent'"
        ),
        1
    );
    // Un détachement annulé ne peut pas être rejoué.
    assert!(
        jouer(
            &base,
            "rattacher_branche",
            json!({"affirmation_id": affirmation})
        )
        .is_err()
    );
}

#[test]
fn detacher_par_paire_parent_enfant() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(
        &base,
        "detacher_branche",
        json!({"parent_id": 5, "enfant_id": 4, "motif": "test"}),
    )
    .unwrap();
    assert_eq!(r["relation_id"], 4);
    assert_eq!(r["personnes_detachees_de_la_lignee"], 1);
}

#[test]
fn ajouter_relation_refuse_cycles_doublons_et_auto_lien() {
    let base = BaseGraphe::nouvelle();
    // 1 est un descendant de 5 : faire de 1 le parent de 5 créerait un cycle.
    assert!(
        jouer(
            &base,
            "ajouter_relation",
            json!({"type": "parent", "personne_a": 1, "personne_b": 5})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "ajouter_relation",
            json!({"type": "parent", "personne_a": 2, "personne_b": 1})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "ajouter_relation",
            json!({"type": "époux", "personne_a": 3, "personne_b": 2})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "ajouter_relation",
            json!({"type": "parent", "personne_a": 1, "personne_b": 1})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "ajouter_relation",
            json!({"type": "parent", "personne_a": 1, "personne_b": 99})
        )
        .is_err()
    );
    let ok = jouer(
        &base,
        "ajouter_relation",
        json!({"type": "parent", "personne_a": 5, "personne_b": 3}),
    )
    .unwrap();
    assert!(ok["relation_id"].as_i64().unwrap() > 5);
}

#[test]
fn creer_et_modifier_une_personne_puis_ajouter_un_evenement() {
    let base = BaseGraphe::nouvelle();
    let r = jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Marie", "nom": "Dupont", "sexe": "F"}),
    )
    .unwrap();
    assert_eq!(r["nom_complet"], "Marie DUPONT");
    let id = r["personne_id"].as_i64().unwrap();
    let m = jouer(
        &base,
        "modifier_personne",
        json!({"id": id, "nom": "Durand"}),
    )
    .unwrap();
    assert_eq!(m["nom_complet"], "Marie DURAND");
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM persons WHERE id = {id} AND sex = 'F'")
        ),
        1
    );
    jouer(
        &base,
        "ajouter_evenement",
        json!({"personne_id": id, "type": "naissance", "date": "1700", "lieu": "Metz"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM events WHERE person_id = {id}")
        ),
        1
    );
    assert!(jouer(&base, "modifier_personne", json!({"id": id})).is_err());
    assert!(jouer(&base, "modifier_personne", json!({"id": 999, "nom": "X"})).is_err());
    assert!(
        jouer(
            &base,
            "creer_personne",
            json!({"prenoms": "A", "nom": "B", "sexe": "Z"})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "ajouter_evenement",
            json!({"personne_id": 999, "type": "décès"})
        )
        .is_err()
    );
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
             INSERT INTO evidence (claim, relation_id, certainty) VALUES ('x', 6, 'B');
             INSERT INTO sources (id, label) VALUES (1, 'Acte');
             INSERT INTO readings (id, source_id) VALUES (1, 1);
             INSERT INTO reading_targets (reading_id, target_key, person_id) VALUES (1, 'person:6', 6);
             INSERT INTO reading_targets (reading_id, target_key, relation_id) VALUES (1, 'relation:6', 6);
             CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
             INSERT INTO parametres VALUES ('filae.personne.6', 'guid-6'), ('filae.personne.2', 'guid-2');
             INSERT INTO events (person_id, kind, details) VALUES (6, 'profession', 'Laboureur');",
        )
        .unwrap();
    }
    // Deux personnes reliées entre elles ne sont pas des doublons.
    assert!(
        jouer(
            &base,
            "fusionner_personnes",
            json!({"garde_id": 2, "absorbe_id": 3, "motif": "x"})
        )
        .is_err()
    );
    // Ascendant et descendant : cycle refusé.
    assert!(
        jouer(
            &base,
            "fusionner_personnes",
            json!({"garde_id": 1, "absorbe_id": 5, "motif": "x"})
        )
        .is_err()
    );
    let r = jouer(
        &base,
        "fusionner_personnes",
        json!({"garde_id": 2, "absorbe_id": 6, "motif": "même homme"}),
    )
    .unwrap();
    assert_eq!(r["relations_doublons_fusionnees"], 1);
    assert_eq!(
        compte(&base, "SELECT COUNT(*) FROM persons WHERE id = 6"),
        0
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM events WHERE person_id = 2 AND details = 'Laboureur'"
        ),
        1
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM relations WHERE person_a = 2 AND person_b = 1"
        ),
        1
    );
    // La preuve de la relation doublon a été reportée sur la relation conservée (1).
    assert_eq!(
        compte(&base, "SELECT COUNT(*) FROM evidence WHERE relation_id = 1"),
        2
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM persons WHERE id = 2 AND notes LIKE '%même homme%'"
        ),
        1
    );
    // Les lectures suivent, et le lien Filae de la fiche disparue est oublié.
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM reading_targets WHERE target_key IN ('person:2', 'relation:1')"
        ),
        2
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM parametres WHERE cle LIKE 'filae.personne.%'"
        ),
        1
    );
}

#[test]
fn supprimer_evenement_et_personne_avec_garde_fous() {
    let base = BaseGraphe::nouvelle();
    // Personne reliée : refus.
    assert!(jouer(&base, "supprimer_personne", json!({"id": 4, "motif": "x"})).is_err());
    let nouvelle = jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Test", "nom": "Isolé"}),
    )
    .unwrap();
    let id = nouvelle["personne_id"].as_i64().unwrap();
    let ev = jouer(
        &base,
        "ajouter_evenement",
        json!({"personne_id": id, "type": "naissance"}),
    )
    .unwrap();
    let evenement = ev["evenement_id"].as_i64().unwrap();
    jouer(
        &base,
        "modifier_evenement",
        json!({"id": evenement, "date": "1650"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM events WHERE id = {evenement} AND date = '1650'")
        ),
        1
    );
    assert!(jouer(&base, "modifier_evenement", json!({"id": evenement})).is_err());
    jouer(
        &base,
        "supprimer_evenement",
        json!({"id": evenement, "motif": "saisie erronée"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM events WHERE id = {evenement}")
        ),
        0
    );
    assert!(
        jouer(
            &base,
            "supprimer_evenement",
            json!({"id": evenement, "motif": "x"})
        )
        .is_err()
    );
    jouer(
        &base,
        "supprimer_personne",
        json!({"id": id, "motif": "doublon de saisie"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM persons WHERE id = {id}")
        ),
        0
    );
}

#[test]
fn supprimer_evenement_nettoie_aussi_les_anciennes_references() {
    let base = BaseGraphe::nouvelle();
    let nouvelle = jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Test", "nom": "Legacy"}),
    )
    .unwrap();
    let personne = nouvelle["personne_id"].as_i64().unwrap();
    let ev = jouer(
        &base,
        "ajouter_evenement",
        json!({"personne_id": personne, "type": "naissance"}),
    )
    .unwrap();
    let evenement = ev["evenement_id"].as_i64().unwrap();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TABLE legacy_event_refs (event_id INTEGER REFERENCES events(id));
             INSERT INTO evidence (claim, event_id, certainty) VALUES ('ancien', {evenement}, 'A');
             INSERT INTO legacy_event_refs (event_id) VALUES ({evenement});"
        ))
        .unwrap();

    jouer(
        &base,
        "supprimer_evenement",
        json!({"id": evenement, "motif": "ancienne référence"}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM evidence WHERE event_id = {evenement}")
        ),
        0
    );
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM legacy_event_refs WHERE event_id = {evenement}")
        ),
        0
    );
    assert_eq!(
        compte(
            &base,
            &format!("SELECT COUNT(*) FROM events WHERE id = {evenement}")
        ),
        0
    );
}

#[test]
fn detacher_garde_preuves_details_et_lectures_sans_les_ceder_a_une_autre_relation() {
    let base = BaseGraphe::nouvelle();
    // 6 est la dernière relation : son numéro sera repris par la suivante.
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO relations (id, person_a, person_b, kind) VALUES (6, 5, 3, 'parent');
             INSERT INTO evidence (claim, relation_id, certainty) VALUES ('acte', 6, 'A');
             INSERT INTO parentage_details (relation_id, lien_type) VALUES (6, 'adoptif');
             INSERT INTO claims (subject_type, subject_id, proposition, status, certainty)
                VALUES ('relation', 6, 'filiation', 'supported', 'A');
             INSERT INTO sources (id, label) VALUES (1, 'Acte');
             INSERT INTO readings (id, source_id) VALUES (1, 1);
             INSERT INTO reading_targets (reading_id, target_key, relation_id) VALUES (1, 'relation:6', 6);",
        )
        .unwrap();
    let dependances = |id: i64| {
        [
            format!("SELECT COUNT(*) FROM evidence WHERE relation_id = {id} AND certainty = 'A'"),
            format!("SELECT COUNT(*) FROM parentage_details WHERE relation_id = {id} AND lien_type = 'adoptif'"),
            format!("SELECT COUNT(*) FROM reading_targets WHERE relation_id = {id}"),
            format!("SELECT COUNT(*) FROM claims WHERE subject_type = 'relation' AND subject_id = {id} AND certainty = 'A'"),
        ]
        .map(|sql| compte(&base, &sql))
    };
    assert_eq!(dependances(6), [1; 4]);
    let r = jouer(
        &base,
        "detacher_branche",
        json!({"relation_id": 6, "motif": "test"}),
    )
    .unwrap();

    let autre = jouer(
        &base,
        "ajouter_relation",
        json!({"type": "parent", "personne_a": 4, "personne_b": 3}),
    )
    .unwrap();
    assert_eq!(autre["relation_id"], 6, "SQLite reprend le numéro libéré");
    assert_eq!(
        dependances(6),
        [0; 4],
        "la nouvelle relation ne doit hériter d'aucune preuve"
    );

    // Le numéro est pris : le rattachement attend qu'il soit libre.
    let affirmation = json!({"affirmation_id": r["affirmation_id"]});
    assert!(jouer(&base, "rattacher_branche", affirmation.clone()).is_err());
    jouer(
        &base,
        "detacher_branche",
        json!({"relation_id": 6, "motif": "test"}),
    )
    .unwrap();
    jouer(&base, "rattacher_branche", affirmation).unwrap();
    assert_eq!(dependances(6), [1; 4]);
}

#[test]
fn un_agent_ne_leve_pas_la_protection_d_une_personne() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name, notes) VALUES
                (10, 'Récent TEST', NULL), (11, 'Privé TEST', '[privé] à taire'), (12, 'Ancien TEST', NULL);
             INSERT INTO events (id, person_id, kind, date) VALUES
                (20, 10, 'naissance', '1950'), (21, 11, 'naissance', '1890'), (22, 12, 'naissance', '1700');",
        )
        .unwrap();
    for (outil, valeur) in [
        ("modifier_evenement", json!({"id": 20, "date": "1850"})),
        (
            "modifier_evenement",
            json!({"id": 20, "type": "profession"}),
        ),
        ("supprimer_evenement", json!({"id": 20, "motif": "x"})),
        (
            "ajouter_evenement",
            json!({"personne_id": 11, "type": "décès", "date": "1950"}),
        ),
        ("modifier_personne", json!({"id": 11, "notes": "rien"})),
        (
            "fusionner_personnes",
            json!({"garde_id": 12, "absorbe_id": 11, "motif": "x"}),
        ),
    ] {
        let erreur = jouer(&base, outil, valeur.clone()).unwrap_err().to_string();
        assert!(erreur.contains("protégée"), "{outil} {valeur} : {erreur}");
    }
    // Refus complet : rien n'a été écrit.
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM events WHERE id = 20 AND date = '1950' AND kind = 'naissance'"
        ),
        1
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM persons WHERE id = 11 AND notes LIKE '[privé]%'"
        ),
        1
    );
    // Le travail courant reste possible.
    jouer(
        &base,
        "ajouter_evenement",
        json!({"personne_id": 10, "type": "profession"}),
    )
    .unwrap();
    jouer(
        &base,
        "modifier_evenement",
        json!({"id": 20, "date": "12 MAR 1950"}),
    )
    .unwrap();
    jouer(
        &base,
        "modifier_evenement",
        json!({"id": 22, "date": "1701"}),
    )
    .unwrap();
}

/// Contenu de toutes les tables que l'édition peut toucher.
fn contenu(base: &BaseGraphe) -> String {
    let conn = Connection::open(&base.0).unwrap();
    let mut texte = String::new();
    for table in [
        "persons",
        "events",
        "relations",
        "evidence",
        "claims",
        "parentage_details",
        "union_details",
        "reading_targets",
        "media_people",
        "media_events",
        "event_date_bounds",
        "parametres",
    ] {
        let mut requete = conn
            .prepare(&format!("SELECT rowid, * FROM {table} ORDER BY rowid"))
            .unwrap();
        let n = requete.column_count();
        let mut lignes = requete.query([]).unwrap();
        while let Some(ligne) = lignes.next().unwrap() {
            let valeurs: Vec<_> = (0..n)
                .map(|i| format!("{:?}", ligne.get_ref(i).unwrap()))
                .collect();
            texte.push_str(&format!("{table} {}\n", valeurs.join("|")));
        }
    }
    texte
}

fn base_a_annuler() -> BaseGraphe {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name, notes) VALUES (6, 'Père TEST bis', 'l''autre \"fiche\"'), (7, 'Isolé TEST', NULL);
             INSERT INTO relations (id, person_a, person_b, kind) VALUES (6, 6, 1, 'parent'), (7, 6, 3, 'époux');
             INSERT INTO evidence (claim, relation_id, certainty) VALUES ('x', 6, 'B');
             INSERT INTO parentage_details (relation_id, lien_type) VALUES (1, 'inconnu'), (6, 'biologique');
             INSERT INTO events (id, person_id, kind, date) VALUES (30, 6, 'naissance', '1700'), (31, 7, 'décès', '1790');
             INSERT INTO evidence (claim, event_id, certainty) VALUES ('y', 31, 'A');
             INSERT INTO claims (subject_type, subject_id, proposition, status) VALUES ('person', 6, 'p', 'proposed'), ('event', 31, 'e', 'proposed');
             INSERT INTO sources (id, label) VALUES (1, 'Acte');
             INSERT INTO readings (id, source_id) VALUES (1, 1);
             INSERT INTO reading_targets (reading_id, target_key, person_id) VALUES (1, 'person:6', 6), (1, 'person:2', 2);
             INSERT INTO reading_targets (reading_id, target_key, relation_id) VALUES (1, 'relation:6', 6);
             INSERT INTO reading_targets (reading_id, target_key, event_id) VALUES (1, 'event:31', 31);
             INSERT INTO media (id, filename) VALUES (1, 'a.jpg');
             INSERT INTO media_people (media_id, person_id) VALUES (1, 6), (1, 2), (1, 7);
             CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
             INSERT INTO parametres VALUES ('filae.personne.6', 'guid-6'), ('filae.personne.7', 'guid-7');",
        )
        .unwrap();
    base
}

#[test]
fn annuler_rend_la_base_identique_pour_chaque_edition_destructive() {
    for (outil, valeur) in [
        (
            "fusionner_personnes",
            json!({"garde_id": 2, "absorbe_id": 6, "motif": "même homme"}),
        ),
        ("supprimer_personne", json!({"id": 7, "motif": "x"})),
        ("supprimer_evenement", json!({"id": 31, "motif": "x"})),
        (
            "modifier_personne",
            json!({"id": 6, "nom": "Autre", "notes": "n"}),
        ),
        (
            "modifier_evenement",
            json!({"id": 30, "date": "1701", "lieu": "Metz"}),
        ),
    ] {
        let base = base_a_annuler();
        let avant = contenu(&base);
        let r = jouer(&base, outil, valeur).unwrap();
        assert_ne!(contenu(&base), avant, "{outil}");
        let annulation = json!({"annulation_id": r["pour_annuler"]["annulation_id"]});
        jouer(&base, "annuler_ecriture", annulation.clone()).unwrap();
        assert_eq!(contenu(&base), avant, "{outil}");
        assert_eq!(
            compte(&base, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
            0
        );
        assert!(
            jouer(&base, "annuler_ecriture", annulation).is_err(),
            "déjà annulée"
        );
    }
}

#[test]
fn annuler_refuse_si_une_ligne_a_change_depuis() {
    let base = base_a_annuler();
    let fusion = jouer(
        &base,
        "fusionner_personnes",
        json!({"garde_id": 2, "absorbe_id": 6, "motif": "x"}),
    )
    .unwrap();
    let suppression = jouer(&base, "supprimer_personne", json!({"id": 7, "motif": "x"})).unwrap();
    // La fiche gardée est retouchée, et le numéro 7 est repris par quelqu'un d'autre.
    jouer(
        &base,
        "modifier_personne",
        json!({"id": 2, "notes": "relue"}),
    )
    .unwrap();
    let nouvelle = jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Autre", "nom": "Test"}),
    )
    .unwrap();
    let conn = Connection::open(&base.0).unwrap();
    conn.execute(
        "UPDATE persons SET id = 7 WHERE id = ?1",
        [nouvelle["personne_id"].as_i64().unwrap()],
    )
    .unwrap();
    let avant = contenu(&base);
    for ecriture in [&fusion, &suppression] {
        let id = &ecriture["pour_annuler"]["annulation_id"];
        assert!(jouer(&base, "annuler_ecriture", json!({"annulation_id": id})).is_err());
        assert_eq!(contenu(&base), avant, "un refus ne change rien");
    }
    assert!(jouer(&base, "annuler_ecriture", json!({"annulation_id": 999})).is_err());
}

#[test]
fn annuler_ne_leve_pas_non_plus_la_protection() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (10, 'Récent TEST');
             INSERT INTO events (id, person_id, kind, date) VALUES (20, 10, 'naissance', '1950');",
        )
        .unwrap();
    // La note privée protège seule, le temps de vieillir la naissance.
    let note = jouer(
        &base,
        "modifier_personne",
        json!({"id": 10, "notes": "[privé]"}),
    )
    .unwrap();
    jouer(
        &base,
        "modifier_evenement",
        json!({"id": 20, "date": "1850"}),
    )
    .unwrap();
    let annulation = json!({"annulation_id": note["pour_annuler"]["annulation_id"]});
    let erreur = jouer(&base, "annuler_ecriture", annulation)
        .unwrap_err()
        .to_string();
    assert!(erreur.contains("protégée"), "{erreur}");
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM persons WHERE id = 10 AND notes = '[privé]'"
        ),
        1
    );
}

#[test]
fn annuler_refuse_si_la_fiche_filae_a_change_de_personne() {
    let base = base_a_annuler();
    let r = jouer(&base, "supprimer_personne", json!({"id": 7, "motif": "x"})).unwrap();
    Connection::open(&base.0)
        .unwrap()
        .execute(
            "INSERT INTO parametres (rowid, cle, valeur) VALUES (50, 'filae.personne.4', 'guid-7')",
            [],
        )
        .unwrap();
    let annulation = json!({"annulation_id": r["pour_annuler"]["annulation_id"]});
    let erreur = jouer(&base, "annuler_ecriture", annulation)
        .unwrap_err()
        .to_string();
    assert!(erreur.contains("Filae"), "{erreur}");
    assert_eq!(
        compte(&base, "SELECT COUNT(*) FROM persons WHERE id = 7"),
        0
    );
}

/// Base avec une source, deux lectures (l'une transcrite, l'autre vide) et
/// des affirmations couvrant les cas d'éligibilité de `valider_affirmation`.
fn base_avec_claims() -> BaseGraphe {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO sources (id, label) VALUES (1, 'Source TEST');
             INSERT INTO readings (id, source_id, transcription) VALUES
                (1, 1, 'Acte lu en entier'), (2, 1, '');
             INSERT INTO claims (id, subject_type, subject_id, proposition, status, certainty) VALUES
                (1, 'person', 1, 'Filiation TEST', 'proposed', 'A'),
                (10, 'person', 1, 'Certitude C', 'proposed', 'C'),
                (11, 'person', 1, 'Sans lecture', 'proposed', 'A'),
                (12, 'person', 1, 'Lecture vide', 'proposed', 'A'),
                (13, 'person', 1, 'Déjà validée', 'supported', 'A'),
                (14, 'person', 2, 'Contredite', 'proposed', 'A'),
                (15, 'person', 2, 'Contradiction', 'rejected', 'B');
             INSERT INTO claim_readings (claim_id, reading_id, stance) VALUES
                (1, 1, 'supports'),
                (10, 1, 'supports'),
                (12, 2, 'supports'),
                (13, 1, 'supports'),
                (14, 1, 'supports'),
                (15, 1, 'supports');",
        )
        .unwrap();
    base
}

#[test]
fn valider_affirmation_applique_la_regle_et_est_annulable() {
    let base = base_avec_claims();
    let r = jouer(&base, "valider_affirmation", json!({"affirmation_id": 1})).unwrap();
    assert_eq!(r["nombre"], 1);
    assert_eq!(r["validees"][0]["nouveau_statut"], "supported");
    assert_eq!(r["validees"][0]["certitude"], "A");
    assert_eq!(r["validees"][0]["lecture_id"], 1);
    assert!(r["pour_annuler"]["annulation_id"].is_i64());
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'supported' AND certainty = 'A'"
        ),
        1
    );
    // Annulation : retour à « proposed ».
    let annulation = json!({"annulation_id": r["pour_annuler"]["annulation_id"]});
    jouer(&base, "annuler_ecriture", annulation).unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'proposed'"
        ),
        1
    );
}

#[test]
fn valider_affirmation_refuse_les_cas_non_eligibles() {
    let base = base_avec_claims();
    // 10 : certitude C ; 11 : sans lecture ; 12 : transcription vide ;
    // 13 : déjà supported ; 14 : contredite par 15 sur la même lecture ; 999 : absente.
    for id in [10, 11, 12, 13, 14, 999] {
        assert!(
            jouer(&base, "valider_affirmation", json!({"affirmation_id": id})).is_err(),
            "affirmation {id} aurait dû être refusée"
        );
    }
    // Aucune de ces affirmations n'a été validée.
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE status = 'supported' AND id <> 13"
        ),
        0
    );
}

#[test]
fn valider_affirmation_en_lot_estatomique() {
    let base = base_avec_claims();
    let r = jouer(
        &base,
        "valider_affirmation",
        json!({"affirmation_ids": [1]}),
    )
    .unwrap();
    assert_eq!(r["nombre"], 1);
    // Annuler pour repartir de « proposed ».
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    // Lot avec un id inéligible (10, certitude C) : toute la transaction est annulée.
    assert!(
        jouer(
            &base,
            "valider_affirmation",
            json!({"affirmation_ids": [1, 10]})
        )
        .is_err()
    );
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'proposed'"
        ),
        1
    );
    // Les deux paramètres ensemble : refus de préparation.
    assert!(
        jouer(
            &base,
            "valider_affirmation",
            json!({"affirmation_id": 1, "affirmation_ids": [1]})
        )
        .is_err()
    );
}

#[test]
fn contrer_affirmation_change_le_statut_avec_motif_et_est_annulable() {
    let base = base_avec_claims();
    let r = jouer(
        &base,
        "contrer_affirmation",
        json!({"affirmation_id": 1, "statut": "disputed", "motif": "acte contraire"}),
    )
    .unwrap();
    assert_eq!(r["nouveau_statut"], "disputed");
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'disputed' AND notes LIKE '%acte contraire%'"
        ),
        1
    );
    // Déjà au même statut : refus.
    assert!(
        jouer(
            &base,
            "contrer_affirmation",
            json!({"affirmation_id": 1, "statut": "disputed", "motif": "x"})
        )
        .is_err()
    );
    // Annulation : retour à « proposed ».
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'proposed'"
        ),
        1
    );
    // Statut invalide : refus de préparation.
    assert!(
        jouer(
            &base,
            "contrer_affirmation",
            json!({"affirmation_id": 1, "statut": "supported", "motif": "x"})
        )
        .is_err()
    );
    // Archive de détachement protégée.
    let detache = jouer(
        &base,
        "detacher_branche",
        json!({"relation_id": 3, "motif": "test"}),
    )
    .unwrap();
    let archive = detache["affirmation_id"].as_i64().unwrap();
    assert!(
        jouer(
            &base,
            "contrer_affirmation",
            json!({"affirmation_id": archive, "statut": "rejected", "motif": "x"})
        )
        .is_err()
    );
}

#[test]
fn remplacer_lecture_renseigne_supersedes_sans_cycle_et_annulable() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO sources (id, label) VALUES (1, 'Source TEST');
             INSERT INTO readings (id, source_id, transcription) VALUES
                (1, 1, 'mauvaise lecture'), (2, 1, 'bonne lecture');",
        )
        .unwrap();
    let r = jouer(
        &base,
        "remplacer_lecture",
        json!({"lecture_id": 2, "remplace_id": 1}),
    )
    .unwrap();
    assert_eq!(r["supersedes"], 1);
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM readings WHERE id = 2 AND supersedes = 1"
        ),
        1
    );
    // Cycle : 1 ne peut pas remplacer 2, qui la remplace déjà.
    assert!(
        jouer(
            &base,
            "remplacer_lecture",
            json!({"lecture_id": 1, "remplace_id": 2})
        )
        .is_err()
    );
    // Auto-référence.
    assert!(
        jouer(
            &base,
            "remplacer_lecture",
            json!({"lecture_id": 1, "remplace_id": 1})
        )
        .is_err()
    );
    // Annulation : le champ redevient NULL.
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM readings WHERE id = 2 AND supersedes IS NULL"
        ),
        1
    );
}

#[test]
fn rattacher_image_lie_le_fichier_au_mur_des_actes() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute(
            "INSERT INTO sources (id, label) VALUES (1, 'Source TEST')",
            [],
        )
        .unwrap();
    // Images factices dans le dossier de la base (temp_dir pour la base de test).
    let dossier = base.0.parent().unwrap().to_path_buf();
    let image = dossier.join("image-test-mcp.jpg");
    std::fs::write(&image, b"\xff\xd8\xff").unwrap();
    let note = dossier.join("note-test-mcp.txt");
    std::fs::write(&note, b"texte").unwrap();
    let premier = jouer(
        &base,
        "rattacher_image",
        json!({"source_id": 1, "fichier": "image-test-mcp.jpg"}),
    )
    .unwrap();
    assert_eq!(premier["fichier"], "image-test-mcp.jpg");
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM sources WHERE id = 1 AND local_file = 'image-test-mcp.jpg'"
        ),
        1
    );
    // Doublon : idempotent, sans nouvelle écriture.
    let second = jouer(
        &base,
        "rattacher_image",
        json!({"source_id": 1, "fichier": "image-test-mcp.jpg"}),
    )
    .unwrap();
    assert_eq!(second["deja_lie"], true);
    // Hors du dossier de la base : refus.
    let dehors = dossier.parent().unwrap().to_string_lossy().to_string();
    assert!(
        jouer(
            &base,
            "rattacher_image",
            json!({"source_id": 1, "fichier": dehors})
        )
        .is_err()
    );
    // Fichier absent, puis extension non image : refus.
    assert!(
        jouer(
            &base,
            "rattacher_image",
            json!({"source_id": 1, "fichier": "absent.jpg"})
        )
        .is_err()
    );
    assert!(
        jouer(
            &base,
            "rattacher_image",
            json!({"source_id": 1, "fichier": "note-test-mcp.txt"})
        )
        .is_err()
    );
    // Annulation de la première écriture : local_file redevient NULL.
    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": premier["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM sources WHERE id = 1 AND local_file IS NULL"
        ),
        1
    );
    let _ = std::fs::remove_file(&image);
    let _ = std::fs::remove_file(&note);
}

#[test]
fn modifier_source_ne_change_que_les_champs_donnes_et_est_annulable() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute(
            "INSERT INTO sources (id, label, reference, local_file)
             VALUES (1, 'Livret TEST', 'original F:\\ancien\\a.jpg', 'a.jpg')",
            [],
        )
        .unwrap();
    let etat = "SELECT COUNT(*) FROM sources WHERE id = 1 AND label = 'Livret TEST'
                AND local_file = 'a.jpg' AND url IS NULL AND reference = ";
    let corrigee = json!({"source_id": 1, "reference": "original F:\\nouveau\\a.jpg"});
    let r = jouer(&base, "modifier_source", corrigee.clone()).unwrap();
    assert_eq!(
        r["avant"],
        json!({"reference": "original F:\\ancien\\a.jpg"})
    );
    assert_eq!(
        compte(&base, &format!("{etat}'original F:\\nouveau\\a.jpg'")),
        1
    );
    // L'ancienne valeur reste dans le journal.
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM research_log WHERE result LIKE '%F:\\ancien\\a.jpg%'"
        ),
        1
    );
    // Même valeur : rien à faire. Aucun champ, ou source inconnue : refus.
    assert_eq!(
        jouer(&base, "modifier_source", corrigee).unwrap()["inchangee"],
        true
    );
    assert!(jouer(&base, "modifier_source", json!({"source_id": 1})).is_err());
    assert!(
        jouer(
            &base,
            "modifier_source",
            json!({"source_id": 99, "label": "x"})
        )
        .is_err()
    );

    jouer(
        &base,
        "annuler_ecriture",
        json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
    )
    .unwrap();
    assert_eq!(
        compte(&base, &format!("{etat}'original F:\\ancien\\a.jpg'")),
        1
    );
}

#[test]
fn valider_affirmation_essai_a_blanc_ne_ecrit_rien() {
    let base = base_avec_claims();
    let r = jouer(
        &base,
        "valider_affirmation",
        json!({"affirmation_ids": [1, 10, 11, 12, 999], "essai": true}),
    )
    .unwrap();
    assert_eq!(r["essai"], true);
    let resultats = r["resultats"].as_array().unwrap();
    assert_eq!(resultats.len(), 5);
    assert_eq!(resultats[0]["eligible"], true); // 1 éligible
    assert_eq!(resultats[1]["eligible"], false); // 10 certitude C
    assert_eq!(resultats[2]["eligible"], false); // 11 sans lecture
    assert_eq!(resultats[3]["eligible"], false); // 12 transcription vide
    assert_eq!(resultats[4]["eligible"], false); // 999 introuvable
    assert!(
        resultats[1]["raison"]
            .as_str()
            .unwrap()
            .contains("certitude")
    );
    // Aucune écriture : statut inchangé, pas de research_log, pas d'annulation.
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claims WHERE id = 1 AND status = 'proposed'"
        ),
        1
    );
    assert_eq!(compte(&base, "SELECT COUNT(*) FROM research_log"), 0);
    assert!(r["pour_annuler"].is_null());
}

#[test]
fn contrer_affirmation_lie_la_lecture_qui_contradit() {
    let base = base_avec_claims();
    let r = jouer(
        &base,
        "contrer_affirmation",
        json!({"affirmation_id": 11, "statut": "rejected", "motif": "relecture du matin", "lecture_id": 1}),
    )
    .unwrap();
    assert_eq!(r["nouveau_statut"], "rejected");
    assert_eq!(r["lecture_id"], 1);
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claim_readings WHERE claim_id = 11 AND reading_id = 1 AND stance = 'contradicts'"
        ),
        1
    );
    // Sans lecture_id : aucune liaison « contradicts ».
    jouer(
        &base,
        "contrer_affirmation",
        json!({
            "affirmation_id": 12, "statut": "disputed", "motif": "x"
        }),
    )
    .unwrap();
    assert_eq!(
        compte(
            &base,
            "SELECT COUNT(*) FROM claim_readings WHERE claim_id = 12 AND stance = 'contradicts'"
        ),
        0
    );
}

/// Cas de la vraie base : affirmation liée à une lecture, et remplacée par une autre.
#[test]
fn supprimer_evenement_et_personne_avec_affirmations_lues_est_reversible() {
    let base = BaseGraphe::nouvelle();
    jouer(
        &base,
        "creer_personne",
        json!({"prenoms": "Seule", "nom": "Test"}),
    )
    .unwrap();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO sources (id, label) VALUES (1, 'Notice');
             INSERT INTO readings (id, source_id) VALUES (1, 1);
             INSERT INTO evidence (claim, event_id, certainty) VALUES ('x', 1, 'B');
             INSERT INTO claims (id, subject_type, subject_id, proposition, supersedes) VALUES
                (1, 'event', 1, 'x', NULL), (2, 'person', 6, 'y', NULL), (3, 'person', 1, 'z', 1);
             INSERT INTO claim_readings (claim_id, reading_id) VALUES (1, 1), (2, 1);",
        )
        .unwrap();
    for (outil, id) in [("supprimer_evenement", 1), ("supprimer_personne", 6)] {
        let avant = compte(&base, "SELECT COUNT(*) FROM claim_readings");
        let r = jouer(&base, outil, json!({"id": id, "motif": "doublon"})).unwrap();
        assert_eq!(
            compte(&base, "SELECT COUNT(*) FROM claim_readings"),
            avant - 1,
            "{outil}"
        );
        assert_eq!(compte(&base, "SELECT COUNT(*) FROM readings"), 1);
        assert_eq!(compte(&base, "SELECT COUNT(*) FROM claims WHERE id = 3"), 1);
        jouer(
            &base,
            "annuler_ecriture",
            json!({"annulation_id": r["pour_annuler"]["annulation_id"]}),
        )
        .unwrap();
        assert_eq!(
            compte(&base, "SELECT COUNT(*) FROM claim_readings"),
            avant,
            "{outil}"
        );
    }
    assert_eq!(
        compte(&base, "SELECT supersedes FROM claims WHERE id = 3"),
        1
    );
}
