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
        match preparer("enregistrer_document", &Self::args(valeur)).unwrap() {
            OperationCatalogue::Enregistrer(operation) => *operation,
            OperationCatalogue::Importer(_) => panic!("opération d'enregistrement attendue"),
        }
    }

    fn import(&self, valeur: Value) -> OperationImport {
        match preparer("importer_documents", &Self::args(valeur)).unwrap() {
            OperationCatalogue::Importer(import) => import,
            OperationCatalogue::Enregistrer(_) => panic!("opération d'import attendue"),
        }
    }

    fn executer(&self, operation: &OperationDocument) -> Result<Value> {
        executer_sur(&self.principale, &self.catalogue, "agent-test", operation)
    }

    fn executer_import(&self, import: &OperationImport) -> Result<Value> {
        executer_import_sur(&self.principale, &self.catalogue, "agent-test", import)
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
fn validation_refuse_texte_sans_nature_et_url_dans_fichier() {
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
                "cle": "doc1", "vue": 2, "fichier": "https://example.invalid/secret.jpg"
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
fn fichier_dans_travail_sources_est_accepte() {
    let base = BaseJetable::nouvelle();
    let dossier = base.dossier.join("travail/sources/doc2");
    std::fs::create_dir_all(&dossier).unwrap();
    std::fs::write(dossier.join("page.jpg"), b"image de test").unwrap();
    let operation = base.operation(json!({
        "cle": "doc2", "vue": 3,
        "fichier": "travail/sources/doc2/page.jpg"
    }));
    base.executer(&operation).unwrap();
    let conn = Connection::open(&base.catalogue).unwrap();
    let (fichier, hash): (String, String) = conn
        .query_row(
            "SELECT fichier, sha256 FROM vues WHERE cle='doc2' AND vue=3",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(fichier, "travail/sources/doc2/page.jpg");
    assert_eq!(hash.len(), 64);
}

#[test]
fn fichier_absolu_hors_de_la_base_est_accepte() {
    let base = BaseJetable::nouvelle();
    let externe = base.dossier.with_extension("externe");
    std::fs::create_dir_all(&externe).unwrap();
    let image = externe.join("page.jpg");
    std::fs::write(&image, b"image hors de la base").unwrap();
    let operation = base.operation(json!({
        "cle": "doc2", "vue": 4,
        "fichier": image.to_string_lossy().to_string()
    }));
    base.executer(&operation).unwrap();
    let conn = Connection::open(&base.catalogue).unwrap();
    let (fichier, hash): (String, String) = conn
        .query_row(
            "SELECT fichier, sha256 FROM vues WHERE cle='doc2' AND vue=4",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let attendu = image
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    // Sans le préfixe `\\?\` de Windows : le chemin doit s'ouvrir partout.
    assert_eq!(fichier, attendu.trim_start_matches("//?/"));
    assert_eq!(hash.len(), 64);
    drop(conn);
    std::fs::remove_dir_all(externe).unwrap();
}

/// Zip d'une seule image, hors du dossier de la base.
fn zip_de_test(base: &BaseJetable, nom: &str, image: &str, octets: &[u8]) -> String {
    use std::io::Write;
    let chemin = base.dossier.join(nom);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&chemin).unwrap());
    zip.start_file(image, zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(octets).unwrap();
    zip.finish().unwrap();
    chemin.to_string_lossy().replace('\\', "/")
}

#[test]
fn image_dans_un_zip_est_verifiee_empreintee_et_retrouvee_par_son_nom() {
    let base = BaseJetable::nouvelle();
    let zip = zip_de_test(&base, "registre.zip", "Livret de famille.jpg", b"image");
    let fichier = format!("{zip}!/Livret de famille.jpg");
    base.executer(&base.operation(json!({"cle": "doc2", "vue": 1, "fichier": fichier})))
        .unwrap();
    let (stocke, hash): (String, String) = Connection::open(&base.catalogue)
        .unwrap()
        .query_row(
            "SELECT fichier, sha256 FROM vues WHERE cle = 'doc2' AND vue = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(stocke, "registre.zip!/Livret de famille.jpg");
    // Empreinte de l'image, pas de l'archive.
    assert_eq!(hash, empreinte_flux(&b"image"[..]).unwrap());

    let trouve = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "livret famille"})),
    )
    .unwrap();
    assert_eq!(trouve["total"], 1);
    assert_eq!(trouve["resultats"][0]["vue"], 1);
    assert!(trouve["resultats"][0]["extrait"].is_null());

    for refuse in [
        format!("{zip}!/absente.jpg"),
        zip.replace("registre", "inconnu") + "!/Livret de famille.jpg",
    ] {
        let operation = base.operation(json!({"cle": "doc2", "vue": 2, "fichier": refuse}));
        assert!(base.executer(&operation).is_err(), "{refuse}");
    }
    for invalide in ["a.zip!/", "a.zip!/../b.jpg", "a.zip!//b.jpg"] {
        let args = BaseJetable::args(json!({"cle": "doc2", "vue": 2, "fichier": invalide}));
        assert!(
            preparer("enregistrer_document", &args).is_err(),
            "{invalide}"
        );
    }
}

#[test]
fn chemins_reseau_sont_refuses_avant_tout_acces() {
    for chemin in [
        r"\\serveur\partage\a.zip",
        "//serveur/partage/a.zip",
        r"\\?\UNC\serveur\partage\a.zip",
        r"\\.\C:\a.zip",
        r"\/serveur/partage/a.zip",
    ] {
        for valeur in [
            json!({"cle": "doc2", "archive": chemin}),
            json!({"cle": "doc2", "vue": 1, "fichier": chemin}),
            json!({"cle": "doc2", "vue": 1, "fichier": format!("{chemin}!/b.jpg")}),
        ] {
            let refus = preparer("enregistrer_document", &BaseJetable::args(valeur));
            assert!(refus.is_err(), "{chemin}");
        }
    }
}

#[test]
fn image_dans_une_archive_7z_est_notee_sans_empreinte() {
    let base = BaseJetable::nouvelle();
    std::fs::write(base.dossier.join("lot.7z"), b"7z").unwrap();
    base.executer(
        &base.operation(json!({"cle": "doc2", "vue": 3, "fichier": "lot.7z!/scan/003.jpg"})),
    )
    .unwrap();
    let (stocke, hash): (String, Option<String>) = Connection::open(&base.catalogue)
        .unwrap()
        .query_row(
            "SELECT fichier, sha256 FROM vues WHERE cle = 'doc2' AND vue = 3",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((stocke.as_str(), hash), ("lot.7z!/scan/003.jpg", None));
}

#[test]
fn archive_du_document_se_note_sans_page_lue_et_suit_un_deplacement() {
    let base = BaseJetable::nouvelle();
    let nom = "_23948~1265154.1820958.zip";
    zip_de_test(&base, nom, "0001.jpg", b"image");
    base.executer(&base.operation(json!({"cle": "doc3", "archive": nom})))
        .unwrap();
    // Le même fichier, déplacé : une seule ligne, nouveau chemin.
    std::fs::create_dir(base.dossier.join("genealogie")).unwrap();
    let ailleurs = format!("genealogie/{nom}");
    std::fs::rename(base.dossier.join(nom), base.dossier.join(&ailleurs)).unwrap();
    base.executer(&base.operation(json!({"cle": "doc3", "archive": ailleurs})))
        .unwrap();
    let fiche = details_dans(&base.catalogue, &BaseJetable::args(json!({"cle": "doc3"}))).unwrap();
    assert_eq!(fiche["acces"].as_array().unwrap().len(), 1);
    assert_eq!(fiche["acces"][0]["type"], "archive");
    assert_eq!(fiche["acces"][0]["fichier"], ailleurs);
    assert_eq!(fiche["document"]["statut"], "lu");

    let trouve = chercher_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"texte": "1265154"})),
    )
    .unwrap();
    assert_eq!(trouve["resultats"][0]["cle"], "doc3");
    // Une image n'est pas une archive ; une archive absente est refusée.
    let args = BaseJetable::args(json!({"cle": "doc3", "archive": "a.jpg"}));
    assert!(preparer("enregistrer_document", &args).is_err());
    let absente = base.operation(json!({"cle": "doc3", "archive": "absente.zip"}));
    assert!(base.executer(&absente).is_err());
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

#[test]
fn mise_a_jour_partielle_des_metadonnees_d_un_document_existant() {
    let base = BaseJetable::nouvelle();
    // Sans vue : mise à jour partielle d'un document existant. Un INSERT
    // partiel violerait les colonnes NOT NULL avant le conflit de cle.
    let operation = base.operation(json!({
        "cle": "doc1", "note": "note remplacée", "statut": "lu"
    }));
    let resultat = base.executer(&operation).unwrap();
    assert_eq!(resultat["resultat"], "document");
    let conn = Connection::open(&base.catalogue).unwrap();
    let (note, statut, depot, titre): (String, String, String, String) = conn
        .query_row(
            "SELECT note, statut, depot, titre FROM documents WHERE cle='doc1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(note, "note remplacée");
    assert_eq!(statut, "lu");
    assert_eq!(depot, "AD12", "les champs absents sont conservés");
    assert_eq!(titre, "CARRIER Etienne I");
}

#[test]
fn etat_regroupe_par_depot_serie_et_statut() {
    let base = BaseJetable::nouvelle();
    let resultat = etat_dans(&base.catalogue, &None).unwrap();
    assert_eq!(resultat["total_documents"], 3);
    assert_eq!(resultat["total_vues"], 1);
    let groupes = resultat["groupes"].as_array().unwrap();
    assert_eq!(groupes.len(), 3);
    assert_eq!(groupes[0]["depot"], "AD12");
    assert_eq!(groupes[0]["statut"], "a_lire");
    assert_eq!(groupes[0]["documents"], 1);
    assert_eq!(groupes[2]["depot"], "AD57");
    assert_eq!(groupes[2]["statut"], "lu");
    // filtre depot insensible à la casse
    let resultat = etat_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"depot": "ad12"})),
    )
    .unwrap();
    assert_eq!(resultat["total_documents"], 2);
    assert_eq!(resultat["groupes"].as_array().unwrap().len(), 2);
}

#[test]
fn details_donne_la_fiche_complete_et_les_textes_integraux() {
    let base = BaseJetable::nouvelle();
    let resultat =
        details_dans(&base.catalogue, &BaseJetable::args(json!({"cle": "doc1"}))).unwrap();
    assert_eq!(resultat["document"]["titre"], "CARRIER Etienne I");
    assert_eq!(resultat["document"]["note"], "note existante");
    assert_eq!(resultat["document"]["statut"], "partiel");
    assert_eq!(resultat["total_vues"], 1);
    assert_eq!(resultat["vues"][0]["vue"], 5);
    assert_eq!(resultat["vues"][0]["texte"], "mariage Hélène DU PORT");
    assert_eq!(resultat["vues"][0]["nature"], "index");
    // cle inconnue : erreur claire plutôt qu'une fiche vide
    assert!(
        details_dans(
            &base.catalogue,
            &BaseJetable::args(json!({"cle": "inconnu"}))
        )
        .is_err()
    );
    // pagination des vues
    let conn = Connection::open(&base.catalogue).unwrap();
    conn.execute(
        "INSERT INTO vues(cle,vue,texte,nature) VALUES ('doc1',6,'autre texte','ocr')",
        [],
    )
    .unwrap();
    drop(conn);
    let page2 = details_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"cle": "doc1", "limite": 1, "page": 2})),
    )
    .unwrap();
    assert_eq!(page2["total_vues"], 2);
    assert_eq!(page2["pages"], 2);
    assert_eq!(page2["vues"].as_array().unwrap().len(), 1);
    assert_eq!(page2["vues"][0]["vue"], 6);
}

#[test]
fn journal_liste_les_ecritures_filtre_et_pagine() {
    let base = BaseJetable::nouvelle();
    // Sans aucune écriture, la table n'existe pas : liste vide, pas d'erreur.
    let vide = journal_dans(&base.catalogue, &None).unwrap();
    assert_eq!(vide["total"], 0);
    assert_eq!(vide["entrees"].as_array().unwrap().len(), 0);

    let operation = base.operation(json!({
        "cle": "doc2", "vue": 1, "resultat": "aucun_resultat"
    }));
    base.executer(&operation).unwrap();
    let operation = base.operation(json!({
        "cle": "doc1", "vue": 6,
        "texte": "Baptême de Jean", "nature": "transcription"
    }));
    base.executer(&operation).unwrap();

    let journal = journal_dans(&base.catalogue, &None).unwrap();
    assert_eq!(journal["total"], 2);
    // plus récent d'abord
    assert_eq!(journal["entrees"][0]["cle"], "doc1");
    assert_eq!(journal["entrees"][0]["outil"], "enregistrer_document");
    assert_eq!(journal["entrees"][0]["agent"], "agent-test");
    assert_eq!(journal["entrees"][0]["resultat"], "trouve");
    assert_eq!(journal["entrees"][1]["resultat"], "aucun_resultat");
    // filtres cle et outil
    let filtre = journal_dans(&base.catalogue, &BaseJetable::args(json!({"cle": "doc2"}))).unwrap();
    assert_eq!(filtre["total"], 1);
    let filtre = journal_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"outil": "importer_documents"})),
    )
    .unwrap();
    assert_eq!(filtre["total"], 0);
    // pagination
    let page2 = journal_dans(
        &base.catalogue,
        &BaseJetable::args(json!({"limite": 1, "page": 2})),
    )
    .unwrap();
    assert_eq!(page2["total"], 2);
    assert_eq!(page2["pages"], 2);
    assert_eq!(page2["entrees"][0]["cle"], "doc2");
}

#[test]
fn import_par_lot_applique_toutes_les_lignes_en_une_transaction() {
    let base = BaseJetable::nouvelle();
    let import = base.import(json!({"lignes": [
        {"cle": "doc4", "depot": "AD12", "serie": "notaires",
         "titre": "Nouveau registre", "cote": "3E9999"},
        {"cle": "doc4", "vue": 1, "texte": "Première page lue",
         "nature": "transcription"},
        {"cle": "doc1", "vue": 7, "resultat": "aucun_resultat"},
        {"cle": "doc2", "statut": "lu"}
    ]}));
    let resultat = base.executer_import(&import).unwrap();
    assert_eq!(resultat["lignes"], 4);
    assert_eq!(resultat["nouveaux_documents"], 1);
    assert_eq!(resultat["resultats"].as_array().unwrap().len(), 4);
    assert!(Path::new(resultat["sauvegarde"].as_str().unwrap()).is_file());

    let conn = Connection::open(&base.catalogue).unwrap();
    // le document créé par la ligne 1 est visible par la ligne 2
    let (titre, statut): (String, String) = conn
        .query_row(
            "SELECT titre, statut FROM documents WHERE cle='doc4'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(titre, "Nouveau registre");
    assert_eq!(statut, "a_lire");
    let (texte, lecteur): (String, String) = conn
        .query_row(
            "SELECT texte, lecteur FROM vues WHERE cle='doc4' AND vue=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(texte, "Première page lue");
    assert_eq!(lecteur, "agent-test");
    let statut: String = conn
        .query_row("SELECT statut FROM documents WHERE cle='doc2'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(statut, "lu");
    // journal : une entrée par ligne, outil importer_documents
    let resultats: Vec<String> = conn
        .prepare(
            "SELECT resultat FROM journal_documents\n\
             WHERE outil='importer_documents' ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        resultats,
        vec!["document", "trouve", "aucun_resultat", "document"]
    );
}

#[test]
fn import_par_lot_est_refuse_sans_rien_ecrire() {
    let base = BaseJetable::nouvelle();
    // ligne 2 : vue sur une cle inconnue sans depot/titre (création interdite)
    let import = base.import(json!({"lignes": [
        {"cle": "doc5", "depot": "AD12", "titre": "Registre éphémère"},
        {"cle": "inconnu", "vue": 1, "resultat": "aucun_resultat"}
    ]}));
    let erreur = base.executer_import(&import).unwrap_err();
    assert!(
        format!("{erreur:#}").contains("ligne 2"),
        "erreur inattendue : {erreur:#}"
    );
    // un résultat négatif ligne 2 sur une transcription posée ligne 1
    let import = base.import(json!({"lignes": [
        {"cle": "doc2", "vue": 1, "texte": "texte posé", "nature": "transcription"},
        {"cle": "doc2", "vue": 1, "resultat": "aucun_resultat"}
    ]}));
    let erreur = base.executer_import(&import).unwrap_err();
    assert!(
        format!("{erreur:#}").contains("ligne 2"),
        "erreur inattendue : {erreur:#}"
    );
    // rien n'a été écrit dans les deux cas
    let conn = Connection::open(&base.catalogue).unwrap();
    let documents: i64 = conn
        .query_row(
            "SELECT count(*) FROM documents WHERE cle='doc5'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(documents, 0, "aucune ligne ne doit être appliquée");
    let vues: i64 = conn
        .query_row("SELECT count(*) FROM vues WHERE cle='doc2'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(vues, 0);
    drop(conn);
    // la table journal n'a même pas été créée : aucun import n'a commencé
    let journal = journal_dans(&base.catalogue, &None).unwrap();
    assert_eq!(journal["total"], 0);
}

#[test]
fn validation_import_refuse_des_lignes_invalides() {
    assert!(preparer("importer_documents", &None).is_err());
    assert!(
        preparer(
            "importer_documents",
            &BaseJetable::args(json!({"lignes": []}))
        )
        .is_err()
    );
    // plus de 200 lignes par appel
    let lignes: Vec<Value> = (0..201)
        .map(|index| json!({"cle": format!("doc{index}"), "depot": "AD12", "titre": "t"}))
        .collect();
    assert!(
        preparer(
            "importer_documents",
            &BaseJetable::args(json!({"lignes": lignes}))
        )
        .is_err()
    );
    // ligne qui n'est pas un objet
    assert!(
        preparer(
            "importer_documents",
            &BaseJetable::args(json!({"lignes": [42]}))
        )
        .is_err()
    );
    // ligne invalide comme pour enregistrer_document (texte sans nature)
    assert!(
        preparer(
            "importer_documents",
            &BaseJetable::args(json!({"lignes": [
                {"cle": "doc1", "vue": 2, "texte": "texte"}
            ]}))
        )
        .is_err()
    );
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
        "documents_etat",
        "document_details",
        "documents_journal",
        "enregistrer_document",
        "importer_documents",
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
    let operation = match preparer(
        "enregistrer_document",
        &BaseJetable::args(json!({
            "cle": cle,
            "vue": 999999,
            "resultat": "aucun_resultat"
        })),
    )
    .unwrap()
    {
        OperationCatalogue::Enregistrer(operation) => *operation,
        OperationCatalogue::Importer(_) => panic!("opération d'enregistrement attendue"),
    };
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
