//! Tests de `sync_control` : validation pure, état local et reprise.
//! Aucun worker ni réseau n'est lancé.

use super::*;
use rusqlite::Connection;
use std::path::PathBuf;

fn args(valeur: Value) -> Option<JsonObject> {
    valeur.as_object().cloned()
}

fn base_temporaire() -> PathBuf {
    let uniques = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dossier = std::env::temp_dir().join(format!(
        "arbre-sync-control-test-{}-{uniques}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dossier).unwrap();
    let base = dossier.join("arbre.db");
    Connection::open(&base)
        .unwrap()
        .execute_batch("CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);")
        .unwrap();
    base
}

#[test]
fn preparer_valide_site_et_action() {
    assert!(preparer(&args(json!({"site": "autre", "action": "stop"}))).is_err());
    assert!(preparer(&args(json!({"site": "filae", "action": "pause"}))).is_err());
    let demande = preparer(&args(json!({"site": "geneanet", "action": "suspend"}))).unwrap();
    assert_eq!(demande.site, Site::Geneanet);
    assert_eq!(demande.action, Action::Suspend);
    assert!(demande.resume().contains("Geneanet"));
}

#[test]
fn etat_expose_controle_et_session() {
    let base = base_temporaire();
    let valeur = etat(&base, Site::Filae).unwrap();
    assert_eq!(valeur["site"], "Filae");
    assert_eq!(valeur["statut"], "IDLE");
    assert!(valeur.get("controle").is_some());
    assert!(valeur.get("job_en_cours").is_some());
    let _ = std::fs::remove_dir_all(base.parent().unwrap());
}

#[test]
fn resume_efface_un_controle_orphelin() {
    reset_control(Site::Geneanet);
    stop_control(Site::Geneanet);
    let base = base_temporaire();
    let demande = preparer(&args(json!({"site": "geneanet", "action": "resume"}))).unwrap();
    let valeur = executer(&base, &demande).unwrap();
    assert_eq!(valeur["action"], "resume");
    assert_eq!(valeur["controle"], "ACTIVE");
    assert_eq!(
        control_status(Site::Geneanet),
        crate::connectors::ControlStatus::Active
    );
    reset_control(Site::Geneanet);
    let _ = std::fs::remove_dir_all(base.parent().unwrap());
}
