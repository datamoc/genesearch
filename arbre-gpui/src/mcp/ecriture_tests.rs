//! Tests des outils d'écriture MCP (phase 2) — inclus depuis `ecriture.rs`.

use super::{executer, preparer};
use crate::mcp::verrou::Verrou;
use rmcp::model::JsonObject;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Base jetable avec le schéma minimal des tables écrites.
struct BaseJetable {
    chemin: PathBuf,
    dossier_tmp: PathBuf,
}

impl BaseJetable {
    fn nouvelle() -> Self {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let chemin = std::env::temp_dir().join(format!(
            "arbre-ecriture-test-{}-{uniques}.db",
            std::process::id()
        ));
        let conn = Connection::open(&chemin).unwrap();
        conn.execute_batch(
            "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT NOT NULL);
             CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL,
                kind TEXT NOT NULL, date TEXT, place TEXT, details TEXT);
             CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT NOT NULL,
                url TEXT, reference TEXT, local_file TEXT, consulted TEXT,
                published INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE readings (id INTEGER PRIMARY KEY, source_id INTEGER NOT NULL,
                locator_type TEXT, locator_value TEXT, region TEXT, transcription TEXT,
                translation TEXT, observation TEXT, reader TEXT,
                read_at TEXT DEFAULT (datetime('now')), supersedes INTEGER);
             CREATE TABLE reading_targets (id INTEGER PRIMARY KEY,
                reading_id INTEGER NOT NULL, target_key TEXT NOT NULL,
                person_id INTEGER, event_id INTEGER, relation_id INTEGER,
                union_relation_id INTEGER, field_name TEXT NOT NULL DEFAULT '');
             CREATE TABLE claims (id INTEGER PRIMARY KEY, subject_type TEXT NOT NULL,
                subject_id INTEGER NOT NULL, proposition TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'proposed', certainty TEXT,
                created_by TEXT, created_at TEXT DEFAULT (datetime('now')),
                supersedes INTEGER, notes TEXT);
             CREATE TABLE claim_readings (id INTEGER PRIMARY KEY,
                claim_id INTEGER NOT NULL, reading_id INTEGER NOT NULL,
                stance TEXT NOT NULL DEFAULT 'supports', note TEXT);
             CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT,
                base TEXT NOT NULL, query TEXT NOT NULL, period TEXT,
                result TEXT NOT NULL, next_step TEXT);
             CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER NOT NULL,
                person_b INTEGER NOT NULL, kind TEXT NOT NULL);
             CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim INTEGER,
                event_id INTEGER, relation_id INTEGER, source_id INTEGER,
                certainty TEXT, reader TEXT, notes TEXT);
             CREATE TABLE help_requests (id INTEGER PRIMARY KEY, question TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO persons (id, full_name) VALUES (1, 'Jean NOIRJEAN'), (2, 'Anne MARTELLI')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events (id, person_id, kind, date, place) VALUES (10, 1, 'naissance', 'ABT 1560', 'Metz')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (id, label, reference) VALUES (30, 'AMM Metz, table GG259', 'GG259')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO readings (id, source_id, locator_type, locator_value, reader)
             VALUES (50, 30, 'vue', '10014', 'test')",
            [],
        )
        .unwrap();
        drop(conn);
        let dossier_tmp = std::env::temp_dir().join("tmp");
        Self {
            chemin,
            dossier_tmp,
        }
    }

    fn args(valeur: Value) -> Option<JsonObject> {
        valeur.as_object().cloned()
    }

    fn compte(&self, table: &str) -> i64 {
        let conn = Connection::open(&self.chemin).unwrap();
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.chemin);
        let _ = std::fs::remove_file(format!("{}.verrou", self.chemin.display()));
        // Nettoie les sauvegardes créées dans <temp>/tmp pour cette base.
        if let Ok(entrees) = std::fs::read_dir(&self.dossier_tmp) {
            let stem = self
                .chemin
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            for entree in entrees.flatten() {
                let nom = entree.file_name().to_string_lossy().to_string();
                if nom.starts_with(&stem) && nom.contains("_avant-mcp-") {
                    let _ = std::fs::remove_file(entree.path());
                }
            }
        }
    }
}

#[test]
fn preparation_refuse_les_parametres_invalides() {
    // Lecture sans source.
    let args = BaseJetable::args(json!({"vue": "10015"}));
    assert!(preparer("enregistrer_lecture", &args).is_err());
    // Lecture avec les deux sources.
    let args = BaseJetable::args(json!({
        "source_id": 30,
        "nouvelle_source": {"label": "X"},
        "vue": "10015"
    }));
    assert!(preparer("enregistrer_lecture", &args).is_err());
    // Affirmation A sans lecture liée : refus (preuve A = acte lu).
    let args = BaseJetable::args(json!({
        "sujet_type": "person", "sujet_id": 1,
        "proposition": "test", "certitude": "A"
    }));
    assert!(preparer("ajouter_affirmation", &args).is_err());
    // Certitude invalide.
    let args = BaseJetable::args(json!({
        "sujet_type": "person", "sujet_id": 1,
        "proposition": "test", "certitude": "X"
    }));
    assert!(preparer("ajouter_affirmation", &args).is_err());
    // Sujet invalide.
    let args = BaseJetable::args(json!({
        "sujet_type": "lieu", "sujet_id": 1,
        "proposition": "test", "certitude": "C"
    }));
    assert!(preparer("ajouter_affirmation", &args).is_err());
    // Outil inconnu.
    assert!(preparer("detruire_tout", &None).is_err());
}

#[test]
fn execution_lecture_cree_source_lecture_cibles_et_journal() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({
        "nouvelle_source": {"label": "AMM Metz, acte test", "reference": "GG259, vue 10015"},
        "vue": "10015",
        "transcription": "Baptême de Jean…",
        "personnes": [1, 2],
        "evenements": [10]
    }));
    let operation = preparer("enregistrer_lecture", &args).unwrap();
    assert!(operation.resume().contains("10015"));
    let resultat = executer(&base.chemin, &operation).unwrap();
    assert_eq!(resultat["cibles"], 3);
    assert!(resultat["source_id"].as_i64().unwrap() > 30);
    assert!(
        resultat["sauvegarde"]
            .as_str()
            .unwrap()
            .contains("_avant-mcp-enregistrer_lecture.db")
    );
    assert_eq!(base.compte("sources"), 2);
    assert_eq!(base.compte("readings"), 2);
    assert_eq!(base.compte("reading_targets"), 3);
    assert_eq!(base.compte("research_log"), 1);
    // La sauvegarde existe bien sur disque.
    assert!(Path::new(resultat["sauvegarde"].as_str().unwrap()).is_file());
}

#[test]
fn execution_affirmation_avec_lecture_liee() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({
        "sujet_type": "person", "sujet_id": 1,
        "proposition": "Jean NOIRJEAN est né à Metz vers 1560",
        "certitude": "A", "lecture_id": 50,
        "notes": "Acte lu dans la vue 10014"
    }));
    let operation = preparer("ajouter_affirmation", &args).unwrap();
    let resultat = executer(&base.chemin, &operation).unwrap();
    assert!(resultat["affirmation_id"].as_i64().unwrap() >= 1);
    assert_eq!(resultat["lecture_id"], 50);
    assert_eq!(base.compte("claims"), 1);
    assert_eq!(base.compte("claim_readings"), 1);
    assert_eq!(base.compte("research_log"), 1);
}

#[test]
fn execution_journal_ajoute_une_entree_sans_double_log() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({
        "requete": "Registres protestants Metz",
        "resultat": "référence Noirjean page 83",
        "prochaine_etape": "lire l'acte"
    }));
    let operation = preparer("journaliser_recherche", &args).unwrap();
    let resultat = executer(&base.chemin, &operation).unwrap();
    assert!(resultat["entree_id"].as_i64().unwrap() >= 1);
    // Une seule entrée : pas de double journalisation pour cet outil.
    assert_eq!(base.compte("research_log"), 1);
}

#[test]
fn execution_refusee_si_verrou_tenu_par_un_autre_processus() {
    let base = BaseJetable::nouvelle();
    let verrou = Verrou::prendre(&base.chemin).unwrap();
    let args = BaseJetable::args(json!({
        "requete": "test", "resultat": "test"
    }));
    let operation = preparer("journaliser_recherche", &args).unwrap();
    // Le verrou est tenu : l'exécution doit échouer proprement, sans écrire.
    assert!(executer(&base.chemin, &operation).is_err());
    assert_eq!(base.compte("research_log"), 0);
    drop(verrou);
}

#[test]
fn execution_echoue_si_cible_inexistante() {
    let base = BaseJetable::nouvelle();
    let args = BaseJetable::args(json!({
        "source_id": 30, "vue": "10015", "personnes": [999]
    }));
    let operation = preparer("enregistrer_lecture", &args).unwrap();
    // La personne 999 n'existe pas : la validation explicite des références
    // fait échouer la transaction (aucune nouvelle lecture ne doit rester,
    // la base de test en contient déjà une : la lecture #50).
    assert!(executer(&base.chemin, &operation).is_err());
    assert_eq!(base.compte("readings"), 1, "transaction annulée");
    assert_eq!(base.compte("reading_targets"), 0);
}

#[test]
fn une_seule_copie_de_la_base_par_heure() {
    let base = BaseJetable::nouvelle();
    let operation = preparer(
        "journaliser_recherche",
        &BaseJetable::args(json!({ "requete": "r", "resultat": "x" })),
    )
    .unwrap();
    let ecrire = || {
        let resultat = executer(&base.chemin, &operation).unwrap();
        PathBuf::from(resultat["sauvegarde"].as_str().unwrap())
    };
    // Une base au nom plus long ne compte pas pour celle-ci.
    let stem = base.chemin.file_stem().unwrap().to_str().unwrap();
    std::fs::create_dir_all(&base.dossier_tmp).unwrap();
    let etrangere = base
        .dossier_tmp
        .join(format!("{stem}_bis_20261231_100000_avant-mcp-x.db"));
    std::fs::write(&etrangere, b"").unwrap();

    let premiere = ecrire();
    assert_ne!(premiere, etrangere);
    assert_eq!(ecrire(), premiere);
    assert_eq!(base.compte("research_log"), 2);

    // Vieillie d'une heure, elle ne suffit plus.
    let ancienne = base
        .dossier_tmp
        .join(format!("{stem}_20261231_100000_avant-mcp-x.db"));
    std::fs::rename(&premiere, &ancienne).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&ancienne)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - super::INTERVALLE_SAUVEGARDE)
        .unwrap();
    let suivante = ecrire();
    assert_ne!(suivante, ancienne);
    assert!(suivante.is_file());
}
