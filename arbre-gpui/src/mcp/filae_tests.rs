//! Tests des outils MCP Filae en lecture locale (phase 3a) — inclus depuis
//! `filae.rs`.

use super::*;
use rusqlite::Connection;
use std::path::PathBuf;

/// Base jetable avec `parametres` et `persons` minimaux.
struct BaseJetable {
    dossier: PathBuf,
    base: PathBuf,
}

impl BaseJetable {
    fn nouvelle() -> Self {
        Self::construire(true)
    }

    fn sans_parametres() -> Self {
        Self::construire(false)
    }

    fn construire(avec_parametres: bool) -> Self {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dossier = std::env::temp_dir().join(format!(
            "arbre-filae-mcp-test-{}-{uniques}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dossier).unwrap();
        let base = dossier.join("arbre.db");
        let conn = Connection::open(&base).unwrap();
        let mut schema = String::from(
            "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT NOT NULL);",
        );
        if avec_parametres {
            schema.push_str(
                "CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);",
            );
        }
        conn.execute_batch(&schema).unwrap();
        drop(conn);
        Self { dossier, base }
    }

    fn parametre(&self, cle: &str, valeur: &str) {
        let conn = Connection::open(&self.base).unwrap();
        conn.execute(
            "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)",
            [cle, valeur],
        )
        .unwrap();
    }

    fn personne(&self, id: i64, nom: &str) {
        let conn = Connection::open(&self.base).unwrap();
        conn.execute(
            "INSERT INTO persons (id, full_name) VALUES (?1, ?2)",
            rusqlite::params![id, nom],
        )
        .unwrap();
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dossier);
    }
}

#[test]
fn sync_state_sans_parametres_est_idle() {
    let base = BaseJetable::sans_parametres();
    let valeur = sync_state(&base.base, &None).unwrap();
    assert_eq!(valeur["site"], "Filae");
    assert_eq!(valeur["statut"], "IDLE");
    assert!(valeur["progression"].is_null());
    assert!(valeur["dernier_rapport"].is_null());
}

#[test]
fn sync_state_reflete_la_machine_a_etats_et_la_progression() {
    let base = BaseJetable::nouvelle();
    base.parametre("connecteur.filae.statut", "SUCCESS");
    base.parametre("connecteur.filae.debut", "2026-12-31T10:00:00Z");
    base.parametre("connecteur.filae.fin", "2026-12-31T10:05:00Z");
    base.parametre("connecteur.filae.rapport", "12 fiches lues, 0 en échec");
    base.parametre("connecteur.filae.progress", "3/12");
    let valeur = sync_state(&base.base, &None).unwrap();
    assert_eq!(valeur["statut"], "SUCCESS");
    assert_eq!(valeur["dernier_debut"], "2026-12-31T10:00:00Z");
    assert_eq!(valeur["derniere_fin"], "2026-12-31T10:05:00Z");
    assert_eq!(valeur["dernier_rapport"], "12 fiches lues, 0 en échec");
    assert_eq!(valeur["progression"], "3/12");
}

#[test]
fn sync_state_statut_inconnu_retombe_sur_idle() {
    let base = BaseJetable::nouvelle();
    base.parametre("connecteur.filae.statut", "BOGUS");
    let valeur = sync_state(&base.base, &None).unwrap();
    assert_eq!(valeur["statut"], "IDLE");
}

#[test]
fn linked_persons_sans_liens_est_vide() {
    let base = BaseJetable::nouvelle();
    let valeur = linked_persons(&base.base, &None).unwrap();
    assert_eq!(valeur["total_liees"], 0);
    assert!(valeur["personnes"].as_array().unwrap().is_empty());
}

#[test]
fn linked_persons_sans_table_parametres_est_vide() {
    let base = BaseJetable::sans_parametres();
    let valeur = linked_persons(&base.base, &None).unwrap();
    assert_eq!(valeur["total_liees"], 0);
}

#[test]
fn linked_persons_liste_les_liens_tries_avec_noms() {
    let base = BaseJetable::nouvelle();
    base.personne(1, "Jean NOIRJEAN");
    base.personne(2, "Anne MARTELLI");
    base.parametre("filae.personne.2", "guid-anne");
    base.parametre("filae.personne.1", "guid-jean");
    // Clé non parsable : ignorée par load_links.
    base.parametre("filae.personne.xxx", "guid-invalide");
    let valeur = linked_persons(&base.base, &None).unwrap();
    assert_eq!(valeur["total_liees"], 2);
    let personnes = valeur["personnes"].as_array().unwrap();
    assert_eq!(personnes.len(), 2);
    assert_eq!(personnes[0]["personne_id"], 1);
    assert_eq!(personnes[0]["nom"], "Jean NOIRJEAN");
    assert_eq!(personnes[0]["filae_guid"], "guid-jean");
    assert_eq!(personnes[1]["personne_id"], 2);
    assert_eq!(personnes[1]["nom"], "Anne MARTELLI");
}

#[test]
fn linked_persons_lien_sans_personne_locale_donne_nom_nul() {
    let base = BaseJetable::nouvelle();
    base.parametre("filae.personne.99", "guid-fantome");
    let valeur = linked_persons(&base.base, &None).unwrap();
    let personnes = valeur["personnes"].as_array().unwrap();
    assert_eq!(personnes.len(), 1);
    assert!(personnes[0]["nom"].is_null());
    assert_eq!(personnes[0]["filae_guid"], "guid-fantome");
}

#[test]
fn linked_persons_borne_par_la_limite() {
    let base = BaseJetable::nouvelle();
    for id in 1..=3 {
        base.personne(id, &format!("Personne {id}"));
        base.parametre(&format!("filae.personne.{id}"), &format!("guid-{id}"));
    }
    let args = serde_json::json!({"limite": 2});
    let args = args.as_object().cloned();
    let valeur = linked_persons(&base.base, &args).unwrap();
    assert_eq!(valeur["total_liees"], 3);
    assert_eq!(valeur["personnes"].as_array().unwrap().len(), 2);
    // Limite absurde : bornée par limit_arg (1..=MAX_LIMIT).
    let args = serde_json::json!({"limite": 0});
    let args = args.as_object().cloned();
    let valeur = linked_persons(&base.base, &args).unwrap();
    assert_eq!(valeur["personnes"].as_array().unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// compare_person (phase 3b) : les garde-fous, sans jamais toucher le réseau
// ---------------------------------------------------------------------------

/// Client de test : coffre en mémoire vide, URLs factices. `resume()`
/// retourne Ok(false) sans aucun accès réseau (aucun jeton).
fn client_sans_session() -> Client {
    Client::with(
        "https://exemple.invalid",
        "https://exemple.invalid",
        std::time::Duration::ZERO,
        std::time::Duration::ZERO,
        Box::new(crate::connectors::MemoryVault::new()),
    )
}

fn args_personne(id: i64) -> Option<JsonObject> {
    serde_json::json!({"personne_id": id}).as_object().cloned()
}

#[test]
fn compare_person_exige_un_identifiant() {
    let base = BaseJetable::nouvelle();
    let erreur = compare_person_avec_client(&base.base, &None, &mut client_sans_session())
        .unwrap_err();
    assert!(format!("{erreur:#}").contains("personne_id"));
}

#[test]
fn compare_person_refuse_si_synchronisation_en_cours() {
    for statut in ["RUNNING", "QUEUED"] {
        let base = BaseJetable::nouvelle();
        base.parametre("connecteur.filae.statut", statut);
        base.parametre("filae.personne.1", "guid-jean");
        let erreur = compare_person_avec_client(
            &base.base,
            &args_personne(1),
            &mut client_sans_session(),
        )
        .unwrap_err();
        let message = format!("{erreur:#}");
        assert!(
            message.contains("synchronisation Filae en cours"),
            "statut {statut} : {message}"
        );
    }
}

#[test]
fn compare_person_refuse_si_personne_non_liee() {
    let base = BaseJetable::nouvelle();
    let erreur = compare_person_avec_client(
        &base.base,
        &args_personne(42),
        &mut client_sans_session(),
    )
    .unwrap_err();
    assert!(format!("{erreur:#}").contains("non liée à Filae"));
}

#[test]
fn compare_person_refuse_sans_session_sans_reseau() {
    // Personne liée, synchro idle, mais coffre vide : resume() rend Ok(false)
    // SANS accès réseau — le refus doit être propre et immédiat.
    let base = BaseJetable::nouvelle();
    base.personne(1, "Jean NOIRJEAN");
    base.parametre("filae.personne.1", "guid-jean");
    let erreur = compare_person_avec_client(
        &base.base,
        &args_personne(1),
        &mut client_sans_session(),
    )
    .unwrap_err();
    let message = format!("{erreur:#}");
    assert!(
        message.contains("session Filae absente ou expirée"),
        "{message}"
    );
}
