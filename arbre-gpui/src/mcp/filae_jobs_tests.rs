//! Tests des jobs Filae asynchrones (phase 3d) — inclus depuis `filae_jobs.rs`.
//! Aucun test ne lance de worker thread, ne touche le vrai coffre Windows ni
//! le réseau : seuls la préparation, l'enfilement, le statut, l'annulation et
//! les garde-fous précédant toute création de client sont testés.

use super::*;
use crate::connectors::JobStatus;
use rusqlite::Connection;
use std::path::PathBuf;

/// Le tableau de jobs est global à le processus : les tests qui y touchent
/// sont sérialisés pour ne pas se voler mutuellement leurs jobs.
static SERIE: Mutex<()> = Mutex::new(());

/// Base jetable minimale (table `parametres` seule suffit aux garde-fous).
struct BaseJetable {
    dossier: PathBuf,
    base: PathBuf,
}

impl BaseJetable {
    fn nouvelle() -> Self {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dossier = std::env::temp_dir().join(format!(
            "arbre-jobs-mcp-test-{}-{uniques}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dossier).unwrap();
        let base = dossier.join("arbre.db");
        Connection::open(&base)
            .unwrap()
            .execute_batch("CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);")
            .unwrap();
        Self { dossier, base }
    }

    fn statut_session(&self, statut: &str) {
        Connection::open(&self.base)
            .unwrap()
            .execute(
                "INSERT INTO parametres (cle, valeur) VALUES ('connecteur.filae.statut', ?1)",
                [statut],
            )
            .unwrap();
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dossier);
    }
}

fn args(valeur: Value) -> Option<JsonObject> {
    valeur.as_object().cloned()
}

fn demande_start(operation: &str, force: bool) -> DemandeJob {
    preparer(
        "filae_job_start",
        &args(json!({"operation": operation, "force": force})),
    )
    .unwrap()
}

#[test]
fn preparer_valide_les_parametres() {
    // Opération inconnue.
    assert!(preparer("filae_job_start", &args(json!({"operation": "detruire"}))).is_err());
    // Opération absente.
    assert!(preparer("filae_job_start", &args(json!({}))).is_err());
    // Cancel sans job_id.
    assert!(preparer("filae_job_cancel", &args(json!({}))).is_err());
    // Outil inconnu.
    assert!(preparer("filae_job_inconnu", &None).is_err());
    // Valides.
    let demande = demande_start("comparer_fiches", true);
    assert!(demande.resume().contains("comparer_fiches"));
    assert!(demande.resume().contains("forcé"));
    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": 7}))).unwrap();
    assert!(annulation.resume().contains("#7"));
}

#[test]
fn enfiler_puis_statut_puis_annuler() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    let base = BaseJetable::nouvelle();
    let demande = demande_start("telecharger_documents", false);
    let job_id = enfiler(&demande.params).unwrap();

    // Le job est en file, visible par le statut.
    let snapshot = statut(&args(json!({"job_id": job_id}))).unwrap();
    assert_eq!(snapshot["statut"], "QUEUED");
    assert_eq!(snapshot["job_id"], job_id);
    assert!(
        snapshot["type"]
            .as_str()
            .unwrap()
            .contains("telecharger_documents")
    );

    // La liste des jobs le contient aussi (assertion tolérante : le tableau
    // est partagé entre les tests parallèles).
    let liste = statut(&None).unwrap();
    let presents = liste["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["job_id"] == job_id);
    assert!(presents);

    // Statut d'un job inconnu : erreur propre.
    assert!(statut(&args(json!({"job_id": 999_999}))).is_err());

    // Annulation : le job passe à CANCELED.
    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": job_id}))).unwrap();
    let resultat = executer(&base.base, &annulation).unwrap();
    assert_eq!(resultat["statut"], "CANCELED");
    // Annuler un job inconnu : erreur propre.
    let inexistant = preparer("filae_job_cancel", &args(json!({"job_id": 999_999}))).unwrap();
    assert!(executer(&base.base, &inexistant).is_err());
}

#[test]
fn annuler_un_job_en_cours_demande_un_arret_cooperatif() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    crate::connectors::reset_control(Site::Filae);
    let base = BaseJetable::nouvelle();
    let demande = demande_start("comparer_fiches", false);
    let job_id = enfiler(&demande.params).unwrap();
    let snapshot = jobs().start_next(Site::Filae).unwrap().unwrap();
    assert_eq!(snapshot.id, job_id);

    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": job_id}))).unwrap();
    let resultat = executer(&base.base, &annulation).unwrap();
    assert_eq!(resultat["controle"], "STOP_REQUESTED");
    assert_eq!(jobs().get(job_id).unwrap().status, JobStatus::Running);

    // Le checkpoint du worker consomme la demande ; on termine le job factice.
    assert!(checkpoint(Site::Filae).is_err());
    jobs()
        .finish(job_id, Err("arrêt de test".to_string()))
        .unwrap();
    crate::connectors::reset_control(Site::Filae);
}

#[test]
fn enfiler_marque_le_job_queued() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    let base = BaseJetable::nouvelle();
    let demande = demande_start("comparer_fiches", false);
    // On n'appelle pas executer ici : il lancerait un worker thread qui
    // toucherait le vrai coffre. L'enfilement seul est testé.
    let job_id = enfiler(&demande.params).unwrap();
    let snapshot = jobs().get(job_id).unwrap();
    assert_eq!(snapshot.status, JobStatus::Queued);
    // Nettoyage pour ne pas polluer le tableau partagé.
    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": job_id}))).unwrap();
    let _ = executer(&base.base, &annulation);
}

#[test]
fn job_sans_params_echoue_proprement() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    let base = BaseJetable::nouvelle();
    // Job enfile directement sur le tableau, SANS paramètres : le worker ne
    // doit pas paniquer ni toucher au réseau — il échoue avec un message.
    let job_id = jobs().enqueue(Site::Filae, "orphelin").unwrap();
    let snapshot = jobs().start_next(Site::Filae).unwrap().unwrap();
    assert_eq!(snapshot.id, job_id);
    executer_job(&base.base, &snapshot);
    let termine = jobs().get(job_id).unwrap();
    assert_eq!(termine.status, JobStatus::Failed);
    assert!(
        termine
            .message
            .as_deref()
            .unwrap_or("")
            .contains("paramètres"),
        "{:?}",
        termine.message
    );
}

#[test]
fn job_refuse_si_synchronisation_ui_en_cours() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    let base = BaseJetable::nouvelle();
    base.statut_session("RUNNING");
    let demande = demande_start("comparer_fiches", false);
    let job_id = enfiler(&demande.params).unwrap();
    let snapshot = jobs().start_next(Site::Filae).unwrap().unwrap();
    assert_eq!(snapshot.id, job_id);
    // Le garde-fou s'exerce AVANT toute création de client : aucun réseau.
    executer_job(&base.base, &snapshot);
    let termine = jobs().get(job_id).unwrap();
    assert_eq!(termine.status, JobStatus::Failed);
    let message = termine.message.as_deref().unwrap_or("");
    assert!(message.contains("synchronisation en cours"), "{message}");
}

// ---------------------------------------------------------------------------
// Opération envoyer_evenement_document (phase 3c, envoi d'abord)
// ---------------------------------------------------------------------------

#[test]
fn preparer_envoi_exige_ses_parametres() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    // Sans fichier.
    assert!(
        preparer(
            "filae_job_start",
            &args(json!({"operation": "envoyer_evenement_document", "personne_id": 1, "evenement_id": 10}))
        )
        .is_err()
    );
    // Sans personne_id.
    assert!(
        preparer(
            "filae_job_start",
            &args(json!({"operation": "envoyer_evenement_document", "evenement_id": 10, "fichier": "x.jpg"}))
        )
        .is_err()
    );
    // Fichier hors de travail/ : refus à l'exécution, sans mise en file.
    let demande = preparer(
        "filae_job_start",
        &args(json!({
            "operation": "envoyer_evenement_document",
            "personne_id": 1, "evenement_id": 10,
            "fichier": "C:/inexistant/acte.jpg"
        })),
    )
    .unwrap();
    assert!(executer(Path::new("inutilise.db"), &demande).is_err());
}

#[test]
fn preparer_marquage_exige_ses_parametres() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    // Sans media_guid ni titre.
    assert!(
        preparer(
            "filae_job_start",
            &args(json!({"operation": "marquer_source", "personne_id": 1}))
        )
        .is_err()
    );
    // Sans titre.
    assert!(
        preparer(
            "filae_job_start",
            &args(json!({
                "operation": "marquer_source",
                "personne_id": 1, "media_guid": "MED-1"
            }))
        )
        .is_err()
    );
    // evenement_id non positif.
    assert!(
        preparer(
            "filae_job_start",
            &args(json!({
                "operation": "marquer_source",
                "personne_id": 1, "media_guid": "MED-1", "titre": "Acte",
                "evenement_id": 0
            }))
        )
        .is_err()
    );
}

#[test]
fn preparer_marquage_valide_et_enfile() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    let demande = preparer(
        "filae_job_start",
        &args(json!({
            "operation": "marquer_source",
            "personne_id": 3504, "media_guid": "MED-1",
            "titre": "Acte de naissance", "evenement_id": 10028
        })),
    )
    .unwrap();
    assert!(demande.resume().contains("Marquage inSource"));
    assert!(demande.resume().contains("MED-1"));
    assert!(demande.resume().contains("#10028"));

    // Sans evenement_id : opération valide aussi (liaisons existentes conservées).
    let sans_evenement = preparer(
        "filae_job_start",
        &args(json!({
            "operation": "marquer_source",
            "personne_id": 3504, "media_guid": "MED-1", "titre": "Acte de naissance"
        })),
    )
    .unwrap();
    assert!(!sans_evenement.resume().contains("événement local"));

    // L'enfilement porte le bon type, visible dans le statut.
    let job_id = enfiler(&demande.params).unwrap();
    let snapshot = statut(&args(json!({"job_id": job_id}))).unwrap();
    assert_eq!(snapshot["statut"], "QUEUED");
    assert!(
        snapshot["type"]
            .as_str()
            .unwrap()
            .contains("marquer_source"),
        "{:?}",
        snapshot["type"]
    );
    assert!(snapshot["type"].as_str().unwrap().contains("#3504"));

    // Nettoyage du tableau partagé.
    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": job_id}))).unwrap();
    let _ = executer(Path::new("inutilise.db"), &annulation);
}

#[test]
fn preparer_envoi_valide_et_enfile() {
    let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
    // Fichier temporaire existant.
    let dossier = std::env::temp_dir().join(format!("arbre-envoi-test-{}", std::process::id()));
    std::fs::create_dir_all(&dossier).unwrap();
    let fichier = dossier.join("acte.jpg");
    std::fs::write(&fichier, b"image factice").unwrap();
    let chemin = fichier.to_string_lossy().into_owned();

    let demande = preparer(
        "filae_job_start",
        &args(json!({
            "operation": "envoyer_evenement_document",
            "personne_id": 3504, "evenement_id": 10028,
            "fichier": chemin
        })),
    )
    .unwrap();
    assert!(demande.resume().contains("Envoi à Filae"));
    assert!(demande.resume().contains("#10028"));

    // L'enfilement porte le bon type, visible dans le statut.
    let job_id = enfiler(&demande.params).unwrap();
    let snapshot = statut(&args(json!({"job_id": job_id}))).unwrap();
    assert_eq!(snapshot["statut"], "QUEUED");
    assert!(
        snapshot["type"]
            .as_str()
            .unwrap()
            .contains("envoyer_evenement_document"),
        "{:?}",
        snapshot["type"]
    );
    assert!(snapshot["type"].as_str().unwrap().contains("#3504"));

    // Nettoyage du tableau partagé.
    let annulation = preparer("filae_job_cancel", &args(json!({"job_id": job_id}))).unwrap();
    let _ = executer(Path::new("inutilise.db"), &annulation);
    let _ = std::fs::remove_dir_all(&dossier);
}
