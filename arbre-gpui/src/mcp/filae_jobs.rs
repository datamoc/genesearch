//! Jobs Filae asynchrones pour les outils MCP (phase 3d, règle de Michel du
//! 31/12/2026) : une action Filae longue (lot de comparaison, téléchargement
//! de documents — 1 image toutes les 10 s) ne doit jamais bloquer un appel
//! MCP. `filae_job_start` enfile le lot sur le tableau de jobs partagé
//! (`connectors::jobs`, un seul worker par site) et rend la main immédiatement
//! avec un `job_id` ; le travail s'exécute sur un thread de fond ;
//! `filae_job_status` interroge l'avancement et le résultat ;
//! `filae_job_cancel` annule un job encore en file.
//!
//! Garde-fous : un job ne démarre pas si une synchronisation tourne dans
//! l'application (machine à états RUNNING/QUEUED) ni si la session Filae est
//! absente ; la vue Filae refuse de son côté de lancer une synchro pendant
//! qu'un job MCP tourne (voir `ui/filae_ui.rs`). Les outils de jobs sont des
//! outils d'ÉCRITURE : ils passent par les droits d'agent comme les autres.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use rmcp::model::JsonObject;
use serde_json::{Value, json};

use crate::connectors::{JobId, JobSnapshot, Site, SyncStatus, jobs, load_path};
use crate::filae::sync;
use crate::filae::{Client, SyncProgress};
use crate::mcp::tools;

/// Outils de jobs exposés — ce sont des outils d'ÉCRITURE (droits d'agent).
pub const OUTILS_JOBS: [&str; 2] = ["filae_job_start", "filae_job_cancel"];

/// Opérations de lot acceptées par `filae_job_start`.
pub const OPERATIONS: [&str; 2] = ["comparer_fiches", "telecharger_documents"];

/// Paramètres d'un job en file (le `JobSnapshot` ne porte que le type).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Params {
    Lot { operation: String, force: bool },
}

static PARAMS: Mutex<BTreeMap<JobId, Params>> = Mutex::new(BTreeMap::new());

/// Une demande de job validée, sans effet de bord (peut être montrée dans la
/// modale d'autorisation avant exécution).
pub struct DemandeJob {
    pub outil: String,
    operation: Option<String>,
    force: bool,
    job_id: Option<JobId>,
    resume: String,
}

impl DemandeJob {
    pub fn resume(&self) -> &str {
        &self.resume
    }
}

/// Valide les paramètres d'un outil de job. Aucun effet de bord.
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<DemandeJob> {
    match nom {
        "filae_job_start" => {
            let operation = tools::text_arg(args, "operation")?;
            if !OPERATIONS.contains(&operation.as_str()) {
                bail!("operation inconnue : {operation} (attendu : {})", OPERATIONS.join(", "));
            }
            let force = args
                .as_ref()
                .and_then(|a| a.get("force"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let resume = format!(
                "Lot Filae « {operation} »{}",
                if force { " (forcé, fenêtre 7 jours ignorée)" } else { " (fenêtre 7 jours active)" }
            );
            Ok(DemandeJob {
                outil: nom.to_string(),
                operation: Some(operation),
                force,
                job_id: None,
                resume,
            })
        }
        "filae_job_cancel" => {
            let job_id = tools::id_arg(args, "job_id")?;
            Ok(DemandeJob {
                outil: nom.to_string(),
                operation: None,
                force: false,
                job_id: Some(job_id as JobId),
                resume: format!("Annulation du job Filae #{job_id} (s'il est encore en file)"),
            })
        }
        autre => bail!("outil de job inconnu : {autre}"),
    }
}

/// Exécute une demande AUTORISÉE : enfile le lot et lance le worker (start),
/// ou annule un job en file (cancel). Rend la main immédiatement.
pub fn executer(db_path: &Path, demande: &DemandeJob) -> Result<Value> {
    match demande.outil.as_str() {
        "filae_job_start" => {
            let job_id = enfiler(demande)?;
            demarrer_worker(db_path.to_path_buf());
            Ok(json!({
                "job_id": job_id,
                "statut": "QUEUED",
                "operation": demande.operation,
                "force": demande.force,
                "suivi": "interrogez filae_job_status avec ce job_id",
            }))
        }
        "filae_job_cancel" => annuler(demande.job_id.context("job_id requis")?),
        autre => bail!("outil de job inconnu : {autre}"),
    }
}

/// Enfile un lot sur le tableau partagé. Sans thread (testable).
fn enfiler(demande: &DemandeJob) -> Result<JobId> {
    let operation = demande.operation.clone().context("operation requise")?;
    let kind = format!(
        "{}{}",
        operation,
        if demande.force { " (forcé)" } else { "" }
    );
    let job_id = jobs()
        .enqueue(Site::Filae, kind)
        .map_err(|e| anyhow!("{e}"))?;
    PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(job_id, Params::Lot {
            operation,
            force: demande.force,
        });
    Ok(job_id)
}

/// Annule un job encore en file.
fn annuler(job_id: JobId) -> Result<Value> {
    jobs()
        .cancel(job_id)
        .map_err(|e| anyhow!("{e}"))?;
    PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&job_id);
    let snapshot = jobs().get(job_id).context("job introuvable après annulation")?;
    Ok(snapshot_json(&snapshot))
}

/// Lance le thread worker s'il n'en existe pas déjà un qui tournera.
/// Le worker boucle sur la file : plusieurs threads peuvent coexister, le
/// tableau (un seul worker par site) sérialise l'exécution.
fn demarrer_worker(db_path: PathBuf) {
    std::thread::spawn(move || worker(db_path));
}

fn worker(db_path: PathBuf) {
    let board = jobs();
    loop {
        match board.start_next(Site::Filae) {
            Ok(Some(job)) => executer_job(&db_path, &job),
            Ok(None) => break, // file vide : le thread s'arrête
            Err(_) => {
                // Un autre worker exécute un job : on attend son tour.
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    }
}

/// Exécute un job démarré : garde-fous (synchro UI, session), puis le lot,
/// avec progression rapportée au tableau. Termine toujours par `finish`.
fn executer_job(db_path: &Path, job: &JobSnapshot) {
    let board = jobs();
    let params = PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&job.id)
        .cloned();
    let Some(Params::Lot { operation, force }) = params else {
        let _ = board.finish(job.id, Err("paramètres du job introuvables".to_string()));
        return;
    };
    let terme = |board: &crate::connectors::JobBoard, message: String| {
        let _ = board.finish(job.id, Err(message));
        PARAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&job.id);
    };
    // Garde-fou : une synchronisation tourne dans l'application → pas de
    // chevauchement réseau (règle validée avec Michel).
    match load_path(db_path, Site::Filae) {
        Ok(etat) if matches!(etat.status, SyncStatus::Running | SyncStatus::Queued) => {
            return terme(
                board,
                format!(
                    "synchronisation en cours dans l'application (statut {}) — job non démarré",
                    etat.status.as_str()
                ),
            );
        }
        Err(erreur) => return terme(board, format!("{erreur:#}")),
        _ => {}
    }
    // Session Filae : reprise du coffre ; sans jeton, aucun réseau.
    let mut client = Client::new();
    match client.resume() {
        Ok(true) => {}
        Ok(false) => {
            return terme(
                board,
                "session Filae absente ou expirée : reconnectez-vous dans l'onglet Filae de l'application".to_string(),
            );
        }
        Err(erreur) => return terme(board, format!("reprise de session impossible : {erreur}")),
    }
    // Le lot lui-même, avec progression rapportée au tableau et persistée.
    let job_id = job.id;
    let mut progression = |p: &SyncProgress| {
        let _ = board.progress(job_id, p.person_index, p.persons_total);
        let _ = sync::save_progress(db_path, &p.display());
    };
    let resultat: Result<String> = match operation.as_str() {
        "comparer_fiches" => sync::sync_tree(&mut client, db_path, &mut progression, force).map(|r| {
            format!(
                "{} fiches lues, {} en échec, {} différentes, {} écartées (vie privée), {} récentes ignorées (7 jours)",
                r.read(),
                r.failed(),
                r.differing(),
                r.skipped,
                r.recents
            )
        }),
        "telecharger_documents" => {
            let dossier = sync::documents_folder(db_path);
            sync::sync_documents(&mut client, db_path, &dossier, &mut progression, force).map(|r| {
                format!(
                    "{} téléchargés, {} déjà en base, {} sans image, {} écartées (vie privée), {} récentes ignorées (7 jours), {} échecs",
                    r.downloaded,
                    r.already,
                    r.sans_image,
                    r.skipped,
                    r.recents,
                    r.failed
                )
            })
        }
        autre => Err(anyhow!("operation inconnue : {autre}")),
    };
    let _ = board.finish(job.id, resultat.map_err(|e| format!("{e:#}")));
    PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&job.id);
}

/// Statut d'un job (avec `job_id`) ou liste des jobs Filae récents (sans).
/// Outil de LECTURE : aucun droit requis.
pub fn statut(args: &Option<JsonObject>) -> Result<Value> {
    let board = jobs();
    let job_id = args
        .as_ref()
        .and_then(|a| a.get("job_id"))
        .and_then(Value::as_i64);
    match job_id {
        Some(id) if id > 0 => {
            let snapshot = board
                .get(id as JobId)
                .with_context(|| format!("job {id} inconnu"))?;
            Ok(snapshot_json(&snapshot))
        }
        _ => {
            let liste: Vec<Value> = board
                .snapshots(Site::Filae)
                .iter()
                .take(20)
                .map(snapshot_json)
                .collect();
            Ok(json!({ "jobs": liste }))
        }
    }
}

fn snapshot_json(job: &JobSnapshot) -> Value {
    json!({
        "job_id": job.id,
        "site": job.site.label(),
        "type": job.kind,
        "statut": job.status.as_str(),
        "progression": job.progress.map(|(fait, total)| json!({ "fait": fait, "total": total })),
        "message": job.message,
    })
}

#[cfg(test)]
#[path = "filae_jobs_tests.rs"]
mod tests;
