use super::*;
use crate::mcp::verrou::Verrou;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct BaseJetable {
    dossier: PathBuf,
    principale: PathBuf,
    catalogue: PathBuf,
}

impl BaseJetable {
    fn nouvelle() -> Self {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dossier = std::env::temp_dir().join(format!(
            "arbre-documents-test-{}-{uniques}",
            std::process::id()
        ));
        std::fs::create_dir_all(dossier.join("travail/documents")).unwrap();
        let principale = dossier.join("arbre.db");
        std::fs::File::create(&principale).unwrap();
        let catalogue = dossier.join("travail/documents.db");
        let conn = Connection::open(&catalogue).unwrap();
        conn.execute_batch(
            "CREATE TABLE documents(
               cle TEXT PRIMARY KEY, depot TEXT NOT NULL, serie TEXT, titre TEXT NOT NULL,
               cote TEXT, debut TEXT, fin TEXT, url TEXT, nb_vues INTEGER,
               statut TEXT NOT NULL DEFAULT 'a_lire' CHECK(statut IN ('a_lire','partiel','lu','inaccessible')),
               note TEXT, maj TEXT NOT NULL DEFAULT (datetime('now','localtime')));
             CREATE TABLE vues(
               cle TEXT NOT NULL REFERENCES documents(cle), vue INTEGER NOT NULL,
               url_image TEXT, fichier TEXT, sha256 TEXT, texte TEXT,
               nature TEXT CHECK(nature IN ('transcription','index','resume','ocr')),
               lecteur TEXT, source_id INTEGER, maj TEXT NOT NULL DEFAULT (datetime('now','localtime')),
               PRIMARY KEY(cle, vue));",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO documents(cle,depot,serie,titre,cote,debut,fin,url,nb_vues,statut,note) VALUES
               ('doc1','AD12','notaires','CARRIER Etienne I','3E3871','1703','1711','https://example/1',32,'partiel','note existante'),
               ('doc2','AD12','notaires','Autre registre','3E0001','1800','1801',NULL,10,'a_lire',NULL),
               ('doc3','AD57','registres','Hélène MARTIN','REG1','1750','1751',NULL,4,'lu',NULL);
             INSERT INTO vues(cle,vue,texte,nature,lecteur) VALUES
               ('doc1',5,'mariage Hélène DU PORT','index','test');",
        )
        .unwrap();
        drop(conn);
        Self {
            dossier,
            principale,
            catalogue,
        }
    }

    fn args(valeur: Value) -> Option<JsonObject> {
        valeur.as_object().cloned()
    }

    fn operation(&self, valeur: Value) -> OperationDocument {
        preparer("enregistrer_document", &Self::args(valeur)).unwrap()
    }

    fn executer(&self, operation: &OperationDocument) -> Result<Value> {
        executer_sur(&self.principale, &self.catalogue, "agent-test", operation)
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dossier);
    }
}

#[test]
fn recherche_ignore_les_accents_et_distingue_document_et_vue() {
    let base = BaseJetable::nouvelle();
    let resultat = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "helene port"})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["resultats"][0]["type"], "vue");
    assert_eq!(resultat["resultats"][0]["vue"], 5);
    assert!(
        resultat["resultats"][0]["extrait"]
            .as_str()
            .unwrap()
            .contains("Hélène")
    );

    let resultat = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "3e3871"})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["resultats"][0]["type"], "document");
    assert!(resultat["resultats"][0]["vue"].is_null());
}

#[test]
fn recherche_reutilise_un_texte_ocr_deja_enregistre() {
    let base = BaseJetable::nouvelle();
    let conn = Connection::open(&base.catalogue).unwrap();
    conn.execute(
        "INSERT INTO vues(cle,vue,texte,nature,lecteur) VALUES ('doc3',1,?1,'ocr','test')",
        ["mention OCR déjà enregistrée"],
    )
    .unwrap();
    drop(conn);
    let resultat = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "ocr déjà"})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["resultats"][0]["nature"], "ocr");
    assert!(
        resultat["resultats"][0]["extrait"]
            .as_str()
            .unwrap()
            .contains("déjà")
    );
}

#[test]
fn recherche_accepte_un_identifiant_de_vue_texte() {
    let base = BaseJetable::nouvelle();
    let conn = Connection::open(&base.catalogue).unwrap();
    conn.execute(
        "INSERT INTO vues(cle,vue,texte,nature,lecteur) VALUES ('doc3','1747-03-23',?1,'transcription','test')",
        ["acte avec identifiant textuel"],
    )
    .unwrap();
    drop(conn);
    let resultat = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "identifiant textuel"})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["resultats"][0]["vue"], "1747-03-23");
}

#[test]
fn documents_a_lire_filtre_depot_annee_et_statut() {
    let base = BaseJetable::nouvelle();
    let resultat = a_lire_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"depot": "ad12", "annee": 1703})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["documents"][0]["cle"], "doc1");

    let resultat = a_lire_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"depot": "AD12"})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 2, "le document lu est exclu");
    let resultat = a_lire_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"annee": 1703, "limite": 1, "page": 2})),
    )
    .unwrap();
    assert_eq!(resultat["total"], 1);
    assert_eq!(resultat["documents"].as_array().unwrap().len(), 0);
}

#[test]
fn ecriture_upsert_conserve_les_champs_absents_et_journalise() {
    let base = BaseJetable::nouvelle();
    let operation = base.operation(json!({
        "cle": "doc1", "vue": 6,
        "texte": "Baptême de Jean", "nature": "transcription"
    }));
    let resultat = base.executer(&operation).unwrap();
    assert_eq!(resultat["resultat"], "trouve");
    assert!(resultat["journal_id"].as_i64().unwrap() > 0);
    assert!(Path::new(resultat["sauvegarde"].as_str().unwrap()).is_file());

    let conn = Connection::open(&base.catalogue).unwrap();
    let (texte, nature, lecteur): (String, String, String) = conn
        .query_row(
            "SELECT texte, nature, lecteur FROM vues WHERE cle='doc1' AND vue=6",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(texte, "Baptême de Jean");
    assert_eq!(nature, "transcription");
    assert_eq!(lecteur, "agent-test");
    let note: String = conn
        .query_row("SELECT note FROM documents WHERE cle='doc1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(note, "note existante");
    let journal: i64 = conn
        .query_row("SELECT count(*) FROM journal_documents", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(journal, 1);
}

#[test]
fn resultat_negatif_cree_une_vue_sans_texte_sans_changer_le_statut() {
    let base = BaseJetable::nouvelle();
    let operation = base.operation(json!({
        "cle": "doc2", "vue": 1, "resultat": "aucun_resultat"
    }));
    let resultat = base.executer(&operation).unwrap();
    assert_eq!(resultat["resultat"], "aucun_resultat");
    let conn = Connection::open(&base.catalogue).unwrap();
    let (texte, nature, statut): (Option<String>, Option<String>, String) = conn
        .query_row(
            "SELECT v.texte, v.nature, d.statut FROM vues v
             JOIN documents d ON d.cle=v.cle WHERE v.cle='doc2' AND v.vue=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert!(texte.is_none());
    assert!(nature.is_none());
    assert_eq!(statut, "a_lire");
    let resultat_journal: String = conn
        .query_row("SELECT resultat FROM journal_documents", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(resultat_journal, "aucun_resultat");
}

#[test]
fn resultat_negatif_refuse_d_effacer_une_transcription_existante() {
    let base = BaseJetable::nouvelle();
    let operation = base.operation(json!({
        "cle": "doc1", "vue": 5, "resultat": "aucun_resultat"
    }));
    assert!(base.executer(&operation).is_err());
    let conn = Connection::open(&base.catalogue).unwrap();
    let texte: String = conn
        .query_row(
            "SELECT texte FROM vues WHERE cle='doc1' AND vue=5",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(texte.contains("Hélène"));
}

#[test]
fn validation_refuse_texte_sans_nature_et_chemin_hors_arborescence() {
    assert!(
        preparer(
            "enregistrer_document",
            &BaseJetable::args(json!({"cle": "doc1", "vue": 2, "texte": "texte"}))
        )
        .is_err()
    );
    assert!(
        preparer(
            "enregistrer_document",
            &BaseJetable::args(json!({
                "cle": "doc1", "vue": 2, "resultat": "aucun_resultat", "texte": "texte"
            }))
        )
        .is_err()
    );
    assert!(
        preparer(
            "enregistrer_document",
            &BaseJetable::args(json!({
                "cle": "doc1", "vue": 2, "resultat": "aucun_resultat", "source_id": 1
            }))
        )
        .is_err()
    );
    assert!(
        preparer(
            "enregistrer_document",
            &BaseJetable::args(json!({
                "cle": "doc1", "vue": 2, "fichier": "travail/../secret.jpg"
            }))
        )
        .is_err()
    );
    assert!(preparer("autre_outil", &None).is_err());
}

#[test]
fn creation_d_un_document_exige_depot_et_titre() {
    let base = BaseJetable::nouvelle();
    let operation =
        base.operation(json!({"cle": "nouveau", "vue": 1, "resultat": "aucun_resultat"}));
    assert!(base.executer(&operation).is_err());
    let operation = base.operation(json!({
        "cle": "nouveau", "depot": "AD12", "titre": "Nouveau registre"
    }));
    base.executer(&operation).unwrap();
    let conn = Connection::open(&base.catalogue).unwrap();
    let statut: String = conn
        .query_row(
            "SELECT statut FROM documents WHERE cle='nouveau'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(statut, "a_lire");
}

#[test]
fn fichier_local_est_stocke_en_relatif_avec_son_sha256() {
    let base = BaseJetable::nouvelle();
    let dossier = base.dossier.join("travail/documents/doc2");
    std::fs::create_dir_all(&dossier).unwrap();
    std::fs::write(dossier.join("page.jpg"), b"image de test").unwrap();
    let operation = base.operation(json!({
        "cle": "doc2", "vue": 2,
        "fichier": "travail/documents/doc2/page.jpg"
    }));
    let resultat = base.executer(&operation).unwrap();
    assert_eq!(resultat["resultat"], "trouve");
    let conn = Connection::open(&base.catalogue).unwrap();
    let (fichier, hash): (String, String) = conn
        .query_row(
            "SELECT fichier, sha256 FROM vues WHERE cle='doc2' AND vue=2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(fichier, "travail/documents/doc2/page.jpg");
    assert_eq!(hash.len(), 64);
}

#[test]
fn execution_refusee_si_le_verrou_du_catalogue_est_tenu() {
    let base = BaseJetable::nouvelle();
    let verrou = Verrou::prendre(&base.catalogue).unwrap();
    let operation = base.operation(json!({
        "cle": "doc2", "vue": 1, "resultat": "aucun_resultat"
    }));
    assert!(base.executer(&operation).is_err());
    drop(verrou);
    let conn = Connection::open(&base.catalogue).unwrap();
    let nombre: i64 = conn
        .query_row("SELECT count(*) FROM vues WHERE cle='doc2'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(nombre, 0);
}

/// Test de fumée optionnel, à lancer avec ARBRE_TEST_DOCUMENTS_DB et
/// ARBRE_TEST_ARBRE_DB. Il ne fait aucune écriture sur la base indiquée.
#[test]
#[ignore]
fn smoke_catalogue_reel_avec_schema_etendu() {
    let catalogue = PathBuf::from(
        std::env::var("ARBRE_TEST_DOCUMENTS_DB")
            .expect("ARBRE_TEST_DOCUMENTS_DB requis pour ce test"),
    );
    let principale = PathBuf::from(
        std::env::var("ARBRE_TEST_ARBRE_DB").expect("ARBRE_TEST_ARBRE_DB requis pour ce test"),
    );
    assert_eq!(chemin_catalogue(&principale), catalogue);

    let conn = tools::connect(&catalogue).unwrap();
    verifier_schema(&conn).unwrap();
    drop(conn);

    let recherche = chercher_dans(
        &catalogue,
        &BaseJetable::args(json!({"texte": "CARRIER", "limite": 1})),
    )
    .unwrap();
    assert!(recherche["total"].is_number());
    assert!(recherche["resultats"].is_array());

    let liste = a_lire_dans(&catalogue, &BaseJetable::args(json!({"limite": 1}))).unwrap();
    assert!(liste["total"].as_i64().unwrap() > 0);
    assert!(liste["documents"].is_array());

    let noms: Vec<String> = definitions()
        .iter()
        .map(|outil| outil.name.to_string())
        .collect();
    for nom in [
        "chercher_documents",
        "documents_a_lire",
        "enregistrer_document",
    ] {
        assert!(noms.iter().any(|candidat| candidat == nom), "{nom}");
    }
}

/// Vérifie le chemin d'écriture sur une copie jetable de la base indiquée.
#[test]
#[ignore]
fn smoke_ecriture_mcp_sur_copie_du_catalogue_reel() {
    let source = PathBuf::from(
        std::env::var("ARBRE_TEST_DOCUMENTS_DB")
            .expect("ARBRE_TEST_DOCUMENTS_DB requis pour ce test"),
    );
    let principale = PathBuf::from(
        std::env::var("ARBRE_TEST_ARBRE_DB").expect("ARBRE_TEST_ARBRE_DB requis pour ce test"),
    );
    let uniques = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dossier = std::env::temp_dir().join(format!(
        "arbre-documents-smoke-{}-{uniques}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dossier).unwrap();
    let copie = dossier.join("documents.db");
    crate::services::backup_sqlite(&source, &copie).unwrap();

    let cle = {
        let conn = Connection::open(&copie).unwrap();
        conn.query_row(
            "SELECT cle FROM documents ORDER BY cle LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    let operation = preparer(
        "enregistrer_document",
        &BaseJetable::args(json!({
            "cle": cle,
            "vue": 999999,
            "resultat": "aucun_resultat"
        })),
    )
    .unwrap();
    let resultat = executer_sur(&principale, &copie, "smoke-test", &operation).unwrap();
    assert_eq!(resultat["resultat"], "aucun_resultat");
    assert!(Path::new(resultat["sauvegarde"].as_str().unwrap()).is_file());

    let conn = Connection::open(&copie).unwrap();
    let journal: (String, String) = conn
        .query_row(
            "SELECT agent, resultat FROM journal_documents ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        journal,
        ("smoke-test".to_string(), "aucun_resultat".to_string())
    );
    let version: String = conn
        .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, "0.1.0");
    drop(conn);
    let _ = std::fs::remove_dir_all(&dossier);
}
