use super::*;
use std::path::PathBuf;

/// Base jetable avec le schéma minimal utile aux outils.
struct BaseJetable(PathBuf);

impl BaseJetable {
    fn nouvelle() -> Self {
        let path = std::env::temp_dir().join(format!(
            "arbre-mcp-test-{}-{}.db",
            std::process::id(),
            suffixe_aleatoire()
        ));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT NOT NULL,
                    given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
                 CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL,
                    kind TEXT NOT NULL, date TEXT, place TEXT, details TEXT);
                 CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER,
                    person_b INTEGER, kind TEXT);
                 CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT NOT NULL,
                    url TEXT, reference TEXT, local_file TEXT, consulted TEXT,
                    published INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT,
                    base TEXT NOT NULL, query TEXT NOT NULL, period TEXT,
                    result TEXT NOT NULL, next_step TEXT);
                 CREATE TABLE places (id INTEGER PRIMARY KEY, nom TEXT);
                 CREATE TABLE media (id INTEGER PRIMARY KEY, source_id INTEGER,
                    filename TEXT NOT NULL, original_filename TEXT, sha256 TEXT,
                    media_type TEXT NOT NULL DEFAULT 'original', mime_type TEXT,
                    notes TEXT);
                 CREATE TABLE readings (id INTEGER PRIMARY KEY, source_id INTEGER);
                 CREATE TABLE claims (id INTEGER PRIMARY KEY, subject_id INTEGER);
                 CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO persons (id, full_name, given_names, surname) VALUES
                     (1, 'Jean NOIRJEAN', 'Jean', 'NOIRJEAN'),
                     (2, 'Anne MARTELLI', 'Anne', 'MARTELLI'),
                     (3, '100% Naturel', '100%', 'Naturel')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events (id, person_id, kind, date, place) VALUES
                     (10, 1, 'naissance', 'ABT 1560', 'Metz, Moselle, France'),
                     (11, 1, 'décès', '1632', 'Metz, Moselle, France'),
                     (12, 2, 'naissance', 'ABT 1560', 'Metz, Moselle, France')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO relations (id, person_a, person_b, kind)
                 VALUES (20, 1, 2, 'conjoint')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (id, label, reference) VALUES
                     (30, 'AMM Metz, table GG259', 'GG259, vue 10014')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO research_log (id, searched_on, base, query, result)
                 VALUES (40, '2026-12-31', 'arbre.db', 'Registres protestants Metz',
                         'référence Noirjean page 83')",
            [],
        )
        .unwrap();
        drop(conn);
        Self(path)
    }

    fn args(valeur: Value) -> Option<JsonObject> {
        valeur.as_object().cloned()
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn suffixe_aleatoire() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).unwrap();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn stats_comptent_les_tables() {
    let base = BaseJetable::nouvelle();
    let stats = base_stats(&base.0, &None).unwrap();
    assert_eq!(stats["personnes"], 3);
    assert_eq!(stats["evenements"], 3);
    assert_eq!(stats["sources"], 1);
}

#[test]
fn recherche_personnes_par_fragment() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"nom": "noirjean"}));
    let resultat = search_persons(&base.0, &args).unwrap();
    let personnes = resultat["personnes"].as_array().unwrap();
    assert_eq!(personnes.len(), 1);
    assert_eq!(personnes[0]["nom_complet"], "Jean NOIRJEAN");
}

#[test]
fn recherche_echappe_les_metacaracteres_like() {
    let base = BaseJetable::nouvelle();
    // « % » dans le nom ne doit pas devenir un joker : seul le littéral match.
    let args = BaseJetable::args(json!({"nom": "100%"}));
    let resultat = search_persons(&base.0, &args).unwrap();
    let personnes = resultat["personnes"].as_array().unwrap();
    assert_eq!(personnes.len(), 1);
    assert_eq!(personnes[0]["nom_complet"], "100% Naturel");
    // Un « % » seul ne matche que les noms contenant un « % » littéral.
    let args = BaseJetable::args(json!({"nom": "%"}));
    let resultat = search_persons(&base.0, &args).unwrap();
    assert_eq!(resultat["personnes"].as_array().unwrap().len(), 1);
}

#[test]
fn limite_est_bornee() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"nom": "a", "limite": 100000}));
    let resultat = search_persons(&base.0, &args).unwrap();
    assert_eq!(resultat["limite"], MAX_LIMIT);
    let args = BaseJetable::args(json!({"nom": "a", "limite": 0}));
    let resultat = search_persons(&base.0, &args).unwrap();
    assert_eq!(resultat["limite"], 1);
}

#[test]
fn texte_vide_ou_trop_long_est_refuse() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"nom": "   "}));
    assert!(search_persons(&base.0, &args).is_err());
    let long = "x".repeat(MAX_TEXT + 1);
    let args = BaseJetable::args(json!({"nom": long}));
    assert!(search_persons(&base.0, &args).is_err());
}

#[test]
fn fiche_personne_avec_evenements_et_relations() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"id": 1}));
    let fiche = get_person(&base.0, &args).unwrap();
    assert_eq!(fiche["personne"]["nom_complet"], "Jean NOIRJEAN");
    assert_eq!(fiche["evenements"].as_array().unwrap().len(), 2);
    assert_eq!(fiche["relations"].as_array().unwrap().len(), 1);
    assert_eq!(fiche["relations"][0]["nom_b"], "Anne MARTELLI");
    // Identifiant inconnu : erreur propre.
    let args = BaseJetable::args(json!({"id": 999}));
    assert!(get_person(&base.0, &args).is_err());
}

#[test]
fn evenements_par_lieu() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"lieu": "Metz"}));
    let resultat = list_events_at_place(&base.0, &args).unwrap();
    assert_eq!(resultat["evenements"].as_array().unwrap().len(), 3);
    let args = BaseJetable::args(json!({"lieu": "Paris"}));
    let resultat = list_events_at_place(&base.0, &args).unwrap();
    assert_eq!(resultat["evenements"].as_array().unwrap().len(), 0);
}

#[test]
fn source_et_journal_recherche() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({"id": 30}));
    let source = get_source(&base.0, &args).unwrap();
    assert_eq!(source["source"]["reference"], "GG259, vue 10014");
    let args = BaseJetable::args(json!({"texte": "Noirjean"}));
    let journal = search_research_log(&base.0, &args).unwrap();
    assert_eq!(journal["entrees"].as_array().unwrap().len(), 1);
}

#[test]
fn recherche_sans_accents_ni_ordre_des_mots_et_dates_dans_l_ordre() {
    let base = BaseJetable::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name, given_names, surname) VALUES
                    (4, 'Hélène DU PORT DE SAUNHAC', 'Hélène', 'DU PORT DE SAUNHAC');
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                    (13, 4, 'mariage', '08 SEP 1664', '[Château de Messilhac] - Raulhac'),
                    (14, 4, 'naissance', '1581', '[Château de Messilhac] - Raulhac'),
                    (15, 4, 'décès', NULL, '[Château de Messilhac] - Raulhac');",
        )
        .unwrap();
    for nom in ["helene", "HÉLÈNE du port", "saunhac port", "Saunhac-Port"] {
        let trouve = search_persons(&base.0, &BaseJetable::args(json!({"nom": nom}))).unwrap();
        assert_eq!(trouve["personnes"][0]["id"], 4, "{nom}");
        assert_eq!(trouve["total"], 1, "{nom}");
    }
    let args = BaseJetable::args(json!({"lieu": "chateau messilhac", "limite": 2}));
    let lieu = list_events_at_place(&base.0, &args).unwrap();
    assert_eq!(
        (&lieu["evenements"][0]["id"], &lieu["evenements"][1]["id"]),
        (&json!(14), &json!(13))
    );
    assert_eq!(lieu["total"], 3);
    let fiche = get_person(&base.0, &BaseJetable::args(json!({"id": 4}))).unwrap();
    assert_eq!(fiche["evenements"][0]["id"], 14);
    let args = BaseJetable::args(json!({"texte": "metz reference NOIRJEAN"}));
    assert_eq!(search_research_log(&base.0, &args).unwrap()["total"], 1);
}

#[test]
fn base_inexistante_donne_une_erreur_propre() {
    let chemin =
        std::env::temp_dir().join(format!("arbre-mcp-inexistante-{}.db", suffixe_aleatoire()));
    assert!(base_stats(&chemin, &None).is_err());
}
